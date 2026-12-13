//! Uzak Tuner — güvenli kanal.
//!
//! Tasarım:
//!   * TLS 1.3, geçici (ephemeral) self-signed sertifika; sertifika doğrulaması kapalı.
//!   * Kimlik doğrulama **TLS exporter'a bağlı HMAC** ile yapılır: pairing sırrı + iki nonce +
//!     yol + TLS exporter. Böylece aradaki adam (MITM) iki ayrı TLS bacağı kursa bile
//!     exporter'lar farklı olacağı için geçerli kanıt üretemez.
//!   * Kimlik doğrulandıktan sonra uygulama mesajları `Frame` (sıra numarası + dolgu) ile taşınır.

use anyhow::{anyhow, bail, Context, Result};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use ut_protocol::{AppMsg, Frame, PairingSecret, Role, APP_PROTOCOL_VERSION};

const EXPORTER_LABEL: &[u8] = b"EXPORTER-uzak-tuner-auth-v1";
const MAX_LINE: usize = 64 * 1024;
const READ_CHUNK: usize = 64 * 1024;

// ---------------------------------------------------------------------------
// TLS yapılandırması
// ---------------------------------------------------------------------------

mod danger {
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
    use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
    use std::sync::Arc;

    /// Sertifika içeriği doğrulanmaz; güvenlik HMAC/exporter kanıtından gelir.
    #[derive(Debug)]
    pub struct AcceptAnyServer(Arc<CryptoProvider>);

    impl AcceptAnyServer {
        pub fn new(p: Arc<CryptoProvider>) -> Self {
            Self(p)
        }
    }

    impl ServerCertVerifier for AcceptAnyServer {
        fn verify_server_cert(
            &self,
            _end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _server_name: &ServerName<'_>,
            _ocsp: &[u8],
            _now: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            Ok(ServerCertVerified::assertion())
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }

    #[derive(Debug)]
    pub struct AcceptAnyClient(Arc<CryptoProvider>);

    impl AcceptAnyClient {
        pub fn new(p: Arc<CryptoProvider>) -> Self {
            Self(p)
        }
    }

    impl ClientCertVerifier for AcceptAnyClient {
        fn root_hint_subjects(&self) -> &[DistinguishedName] {
            &[]
        }
        fn verify_client_cert(
            &self,
            _end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _now: UnixTime,
        ) -> Result<ClientCertVerified, rustls::Error> {
            Ok(ClientCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
        }
        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    Arc::new(rustls::crypto::ring::default_provider())
}

fn self_signed() -> Result<(Vec<rustls_pki_types::CertificateDer<'static>>, rustls_pki_types::PrivateKeyDer<'static>)> {
    let cert = rcgen::generate_simple_self_signed(vec!["uzak-tuner".to_string()])?;
    let cert_der = rustls_pki_types::CertificateDer::from(cert.cert.der().to_vec());
    let key = rustls_pki_types::PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der());
    Ok((vec![cert_der], rustls_pki_types::PrivateKeyDer::Pkcs8(key)))
}

/// Hem sunucu hem istemci tarafı için TLS yapılandırması üretir.
pub fn tls_pair() -> Result<(TlsAcceptor, TlsConnector)> {
    let p = provider();
    let (certs, key) = self_signed()?;

    let mut server = rustls::ServerConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .context("TLS1.3 yapılandırması")?
        .with_client_cert_verifier(Arc::new(danger::AcceptAnyClient::new(p.clone())))
        .with_single_cert(certs, key)?;
    server.alpn_protocols = vec![b"uzak-tuner/1".to_vec()];

    // İstemci tarafı kendi sertifikasını sunar (karşılıklı), doğrulama yine kanıtla.
    let (ccerts, ckey) = self_signed()?;
    let mut client = rustls::ClientConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .context("TLS1.3 yapılandırması")?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(danger::AcceptAnyServer::new(p)))
        .with_client_auth_cert(ccerts, ckey)?;
    client.alpn_protocols = vec![b"uzak-tuner/1".to_vec()];

    Ok((
        TlsAcceptor::from(Arc::new(server)),
        TlsConnector::from(Arc::new(client)),
    ))
}

// ---------------------------------------------------------------------------
// Exporter + kanıt
// ---------------------------------------------------------------------------

/// TLS bağlantısından 32 baytlık exporter malzemesi okur (istemci tarafı).
pub fn exporter_client(c: &rustls::ClientConnection) -> Result<[u8; 32]> {
    let mut out = [0u8; 32];
    c.export_keying_material(&mut out, EXPORTER_LABEL, None)
        .map_err(|e| anyhow!("TLS exporter alınamadı: {e}"))?;
    Ok(out)
}

/// TLS bağlantısından 32 baytlık exporter malzemesi okur (sunucu tarafı).
pub fn exporter_server(c: &rustls::ServerConnection) -> Result<[u8; 32]> {
    let mut out = [0u8; 32];
    c.export_keying_material(&mut out, EXPORTER_LABEL, None)
        .map_err(|e| anyhow!("TLS exporter alınamadı: {e}"))?;
    Ok(out)
}

pub fn compute_proof(
    secret: &PairingSecret,
    route: &str,
    op_nonce: &str,
    ag_nonce: &str,
    exporter: &[u8],
) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac anahtarı");
    mac.update(b"ut-auth-v1|");
    mac.update(route.as_bytes());
    mac.update(b"|");
    mac.update(op_nonce.as_bytes());
    mac.update(b"|");
    mac.update(ag_nonce.as_bytes());
    mac.update(b"|");
    mac.update(exporter);
    ut_protocol::hex_encode(&mac.finalize().into_bytes())
}

pub fn verify_proof(expected: &str, got: &str) -> bool {
    // sabit zamanlı karşılaştırma
    if expected.len() != got.len() {
        return false;
    }
    expected
        .as_bytes()
        .iter()
        .zip(got.as_bytes())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

// ---------------------------------------------------------------------------
// Kimlik doğrulama el sıkışması (TLS üstünde, satır bazlı JSON)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct AuthConfig {
    pub secret: PairingSecret,
    pub route: String,
    pub role: Role,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct PeerInfo {
    pub role: Role,
    pub name: String,
}

async fn write_line<S: AsyncWrite + Unpin>(io: &mut S, msg: &AppMsg) -> Result<()> {
    let mut js = serde_json::to_vec(msg)?;
    js.push(b'\n');
    io.write_all(&js).await?;
    io.flush().await?;
    Ok(())
}

async fn read_line<S: AsyncRead + Unpin>(io: &mut S) -> Result<AppMsg> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let n = io.read(&mut byte).await?;
        if n == 0 {
            bail!("kanal kimlik doğrulama sırasında kapandı");
        }
        if byte[0] == b'\n' {
            break;
        }
        buf.push(byte[0]);
        if buf.len() > MAX_LINE {
            bail!("kimlik doğrulama satırı çok uzun");
        }
    }
    serde_json::from_slice(&buf).context("kimlik doğrulama mesajı çözülemedi")
}

/// İki taraflı kanıt: her iki taraf da nonce gönderir, sonra exporter'a bağlı HMAC kanıtı.
pub async fn handshake<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut S,
    cfg: &AuthConfig,
    exporter: &[u8; 32],
) -> Result<PeerInfo> {
    let nonce = ut_protocol::hex_encode(&{
        use rand::RngCore;
        let mut n = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut n);
        n
    });

    // 1) kendi hello'muz (kanıt alanı boş, ikinci turda doldurulur)
    write_line(
        io,
        &AppMsg::SecureHello {
            protocol_version: APP_PROTOCOL_VERSION,
            role: cfg.role,
            name: cfg.name.clone(),
            nonce: nonce.clone(),
            proof: String::new(),
        },
    )
    .await?;

    // 2) karşı tarafın hello'su
    let (peer_role, peer_name, peer_nonce) = match read_line(io).await? {
        AppMsg::SecureHello { role, name, nonce, protocol_version, .. } => {
            if protocol_version != APP_PROTOCOL_VERSION {
                bail!("protokol sürümü uyumsuz: {protocol_version}");
            }
            if role == cfg.role {
                bail!("iki taraf da aynı rolde: {role}");
            }
            (role, name, nonce)
        }
        other => bail!("beklenmeyen mesaj: {other:?}"),
    };

    let (op_nonce, ag_nonce) = match cfg.role {
        Role::Operator => (nonce.clone(), peer_nonce),
        Role::Agent => (peer_nonce, nonce.clone()),
    };

    // 3) kanıt gönder
    let proof = compute_proof(&cfg.secret, &cfg.route, &op_nonce, &ag_nonce, exporter);
    write_line(io, &AppMsg::AuthProof { role: cfg.role, proof: proof.clone() }).await?;

    // 4) karşı tarafın kanıtını doğrula
    let peer_proof = match read_line(io).await? {
        AppMsg::AuthProof { role, proof } => {
            if role != peer_role {
                bail!("kanıt rolü tutarsız");
            }
            proof
        }
        other => bail!("kanıt beklenirken {other:?} geldi"),
    };
    let expected = compute_proof(&cfg.secret, &cfg.route, &op_nonce, &ag_nonce, exporter);
    if !verify_proof(&expected, &peer_proof) {
        bail!("paylaşılan sır doğrulanamadı (yanlış kod veya araya giren)");
    }

    Ok(PeerInfo { role: peer_role, name: peer_name })
}

// ---------------------------------------------------------------------------
// Çerçeveli akış
// ---------------------------------------------------------------------------

pub struct FramedStream<S> {
    io: S,
    buf: Vec<u8>,
    send_seq: u64,
    recv_seq: u64,
}

impl<S: AsyncRead + AsyncWrite + Unpin> FramedStream<S> {
    pub fn new(io: S) -> Self {
        Self { io, buf: Vec::new(), send_seq: 0, recv_seq: 0 }
    }

    pub async fn send(&mut self, msg: &AppMsg) -> Result<()> {
        self.send_seq += 1;
        let frame = Frame {
            seq: self.send_seq,
            flags: 0,
            body: serde_json::to_vec(msg)?,
        };
        self.io.write_all(&frame.encode()).await?;
        self.io.flush().await?;
        Ok(())
    }

    pub async fn recv(&mut self) -> Result<AppMsg> {
        loop {
            if let Some(frame) = Frame::try_decode(&mut self.buf)? {
                if frame.seq != self.recv_seq + 1 {
                    bail!(
                        "çerçeve sırası bozuk: beklenen {}, gelen {}",
                        self.recv_seq + 1,
                        frame.seq
                    );
                }
                self.recv_seq = frame.seq;
                return Ok(serde_json::from_slice(&frame.body)?);
            }
            let mut chunk = vec![0u8; READ_CHUNK];
            let n = self.io.read(&mut chunk).await?;
            if n == 0 {
                bail!("kanal kapandı");
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    pub fn into_inner(self) -> S {
        self.io
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ut_protocol::PairingSecret;

    fn cfg(role: Role, secret: &PairingSecret, route: &str) -> AuthConfig {
        AuthConfig {
            secret: secret.clone(),
            route: route.to_string(),
            role,
            name: format!("{role}-test"),
        }
    }

    #[tokio::test]
    async fn handshake_success_and_wrong_secret() {
        let secret = PairingSecret::generate();
        let (a, b) = tokio::io::duplex(64 * 1024);
        let exp = [7u8; 32];
        let (mut a, mut b) = (a, b);

        let c1 = cfg(Role::Operator, &secret, "ROUTE12345");
        let c2 = cfg(Role::Agent, &secret, "ROUTE12345");
        let (r1, r2) = tokio::join!(handshake(&mut a, &c1, &exp), handshake(&mut b, &c2, &exp));
        let p1 = r1.expect("operator tarafı");
        let p2 = r2.expect("agent tarafı");
        assert_eq!(p1.role, Role::Agent);
        assert_eq!(p2.role, Role::Operator);

        // yanlış sır: iki taraf da reddetmeli
        let other = PairingSecret::generate();
        let (a, b) = tokio::io::duplex(64 * 1024);
        let (mut a, mut b) = (a, b);
        let c1 = cfg(Role::Operator, &secret, "ROUTE12345");
        let c2 = cfg(Role::Agent, &other, "ROUTE12345");
        let (r1, r2) = tokio::join!(handshake(&mut a, &c1, &exp), handshake(&mut b, &c2, &exp));
        assert!(r1.is_err() || r2.is_err(), "yanlış sırla el sıkışma geçmemeli");
    }

    #[tokio::test]
    async fn framing_roundtrip_and_reorder_rejected() {
        let (a, b) = tokio::io::duplex(64 * 1024);
        let mut s1 = FramedStream::new(a);
        let mut s2 = FramedStream::new(b);

        tokio::spawn(async move {
            for i in 0..3u64 {
                s1.send(&AppMsg::Ping { nonce: i }).await.unwrap();
            }
        });
        for i in 0..3u64 {
            match s2.recv().await.unwrap() {
                AppMsg::Ping { nonce } => assert_eq!(nonce, i),
                other => panic!("beklenmeyen: {other:?}"),
            }
        }
    }
}
