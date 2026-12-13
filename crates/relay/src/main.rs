use std::net::SocketAddr;
use std::sync::Arc;

/// Relay: düz `ws://` ya da (sertifika verilirse) `wss://` dinler.
///
/// Üretimde TLS'i genelde nginx sonlandırır (`UT_RELAY_TLS_CERT` boş bırakılır). Sertifika
/// verilirse relay kendi TLS'ini açar; bu, nginx'siz kurulumlar ve yerel `wss` testleri içindir.
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Docker/TrueNAS HEALTHCHECK için: süreç içinden /health'e HTTP isteği atar.
    if std::env::args().any(|a| a == "--healthcheck") {
        return healthcheck();
    }

    let addr = std::env::var("UT_RELAY_ADDR").unwrap_or_else(|_| "0.0.0.0:8787".to_string());
    let addr: SocketAddr = addr.parse().map_err(|e| anyhow::anyhow!("adres: {e}"))?;

    let cert = std::env::var("UT_RELAY_TLS_CERT").ok().filter(|s| !s.is_empty());
    let key = std::env::var("UT_RELAY_TLS_KEY").ok().filter(|s| !s.is_empty());

    let acceptor = match (cert, key) {
        (Some(cert), Some(key)) => {
            let certs = load_certs(&cert)?;
            let key = load_key(&key)?;
            let _ = &key;
            let config = rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(certs, key)
                .map_err(|e| anyhow::anyhow!("TLS yapılandırması: {e}"))?;
            // ALPN: WebSocket HTTP/1.1
            let mut config = config;
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            println!("TLS açık: {cert} (ALPN http/1.1)");
            Some(tokio_rustls::TlsAcceptor::from(Arc::new(config)))
        }
        (None, None) => {
            println!("TLS kapalı (TLS'i nginx sonlandıracaksa doğru yapılandırma)");
            None
        }
        _ => anyhow::bail!("UT_RELAY_TLS_CERT ve UT_RELAY_TLS_KEY birlikte verilmeli"),
    };

    ut_relay::serve(addr, ut_relay::DEFAULT_LOBBY_TTL, acceptor).await
}

fn load_certs(path: &str) -> anyhow::Result<Vec<rustls_pki_types::CertificateDer<'static>>> {
    let data = std::fs::read(path).map_err(|e| anyhow::anyhow!("sertifika okunamadı {path}: {e}"))?;
    let mut rd = std::io::BufReader::new(&data[..]);
    let certs: Result<Vec<_>, _> = rustls_pemfile::certs(&mut rd).collect();
    let certs = certs.map_err(|e| anyhow::anyhow!("sertifika PEM çözülemedi: {e}"))?;
    if certs.is_empty() {
        anyhow::bail!("sertifika dosyasında PEM bloğu yok: {path}");
    }
    Ok(certs)
}

fn load_key(path: &str) -> anyhow::Result<rustls_pki_types::PrivateKeyDer<'static>> {
    let data = std::fs::read(path).map_err(|e| anyhow::anyhow!("anahtar okunamadı {path}: {e}"))?;
    let mut rd = std::io::BufReader::new(&data[..]);
    let key = rustls_pemfile::private_key(&mut rd)
        .map_err(|e| anyhow::anyhow!("anahtar PEM çözülemedi: {e}"))?
        .ok_or_else(|| anyhow::anyhow!("anahtar dosyasında PEM bloğu yok: {path}"))?;
    Ok(key)
}

/// `/health` uç noktasını yoklar: 200 dönerse sağlıklı. Kabuk araçlarına bağımlı değil.
fn healthcheck() -> anyhow::Result<()> {
    use std::io::{Read, Write};
    let addr = std::env::var("UT_RELAY_HEALTH_ADDR").unwrap_or_else(|_| "127.0.0.1:8787".to_string());
    let mut sock = std::net::TcpStream::connect(&addr)
        .map_err(|e| anyhow::anyhow!("sağlık kontrolü: {addr} bağlanamadı: {e}"))?;
    sock.set_read_timeout(Some(std::time::Duration::from_secs(3))).ok();
    sock.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut buf = [0u8; 64];
    let n = sock.read(&mut buf)?;
    let head = String::from_utf8_lossy(&buf[..n]);
    if head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200") {
        Ok(())
    } else {
        anyhow::bail!("sağlık kontrolü başarısız: {}", head.lines().next().unwrap_or("yanıt yok"))
    }
}
