//! Uzak Tuner — tel üstü protokol tipleri ve çerçeve kodeği.
//!
//! Katmanlar:
//!   1. `relay`  : dış taşıma, JSON text frame (lobi yönlendirme)
//!   2. `Frame`  : kimlik doğrulandıktan sonraki opak binary çerçeve (sıra + dolgu)
//!   3. `AppMsg` : uygulama mesajları (JSON gövde)

use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

pub const RELAY_PROTOCOL_VERSION: u32 = 1;
pub const APP_PROTOCOL_VERSION: u32 = 1;

/// Yol (route): relay'in görebildiği, herkese açık 10 karakterlik lobi kimliği.
pub const ROUTE_LEN: usize = 10;
const ROUTE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789"; // I,O,0,1 yok
/// Pairing sırrı: 32 bayt = base32 ile 52 karakter (orijinalindeki 52 karakterle aynı boy).
pub const SECRET_BYTES: usize = 32;
/// Resume token'ı: 32 bayt rastgele.
pub const RESUME_BYTES: usize = 32;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProtoError {
    #[error("geçersiz yol uzunluğu")]
    RouteLength,
    #[error("yolda geçersiz karakter")]
    RouteCharset,
    #[error("geçersiz pairing kodu")]
    PairingCode,
    #[error("çerçeve sihirli baytları hatalı")]
    BadMagic,
    #[error("çerçeve çok büyük: {0} bayt")]
    FrameTooLarge(usize),
    #[error("çerçeve dolgusu tutarsız")]
    BadPadding,
}

// ---------------------------------------------------------------------------
// Rol
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Operator,
    Agent,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Operator => "operator",
            Role::Agent => "agent",
        }
    }
    pub fn peer(&self) -> Role {
        match self {
            Role::Operator => Role::Agent,
            Role::Agent => Role::Operator,
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ---------------------------------------------------------------------------
// Yol / sır / kod
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Route(String);

impl Route {
    pub fn generate() -> Self {
        let mut raw = [0u8; ROUTE_LEN];
        rand::thread_rng().fill_bytes(&mut raw);
        let s: String = raw
            .iter()
            .map(|b| ROUTE_ALPHABET[(*b as usize) & 31] as char)
            .collect();
        Route(s)
    }

    pub fn parse(s: &str) -> Result<Self, ProtoError> {
        let s = s.trim().to_ascii_uppercase();
        if s.len() != ROUTE_LEN {
            return Err(ProtoError::RouteLength);
        }
        for c in s.bytes() {
            if !ROUTE_ALPHABET.contains(&c) {
                return Err(ProtoError::RouteCharset);
            }
        }
        Ok(Route(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// 32 baytlık pairing sırrı. Yalnız Operator üretir, relay'e asla gitmez.
#[derive(Clone)]
pub struct PairingSecret([u8; SECRET_BYTES]);

impl PairingSecret {
    pub fn generate() -> Self {
        let mut b = [0u8; SECRET_BYTES];
        rand::thread_rng().fill_bytes(&mut b);
        PairingSecret(b)
    }
    pub fn from_slice(b: &[u8]) -> Result<Self, ProtoError> {
        if b.len() != SECRET_BYTES {
            return Err(ProtoError::PairingCode);
        }
        let mut out = [0u8; SECRET_BYTES];
        out.copy_from_slice(b);
        Ok(PairingSecret(out))
    }
    pub fn as_bytes(&self) -> &[u8; SECRET_BYTES] {
        &self.0
    }
}

impl fmt::Debug for PairingSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PairingSecret([gizli])")
    }
}

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for &b in data {
        buf = (buf << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32[((buf >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(B32[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for c in s.bytes() {
        let v = B32.iter().position(|&x| x == c.to_ascii_uppercase())? as u32;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

/// Kullanıcıya gösterilen tam kod: `ABCDE-23456-XXXX-…` (yol + sır, 4'lü gruplar).
pub fn format_pairing_code(route: &Route, secret: &PairingSecret) -> String {
    let combined = format!("{}{}", route.as_str(), base32_encode(secret.as_bytes()));
    combined
        .as_bytes()
        .chunks(5)
        .map(|c| String::from_utf8_lossy(c).to_string())
        .collect::<Vec<_>>()
        .join("-")
}

pub fn parse_pairing_code(input: &str) -> Result<(Route, PairingSecret), ProtoError> {
    let raw: String = input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase();
    if raw.len() < ROUTE_LEN + 52 {
        return Err(ProtoError::PairingCode);
    }
    let route = Route::parse(&raw[..ROUTE_LEN])?;
    let secret_bytes = base32_decode(&raw[ROUTE_LEN..ROUTE_LEN + 52]).ok_or(ProtoError::PairingCode)?;
    let secret = PairingSecret::from_slice(&secret_bytes[..SECRET_BYTES])?;
    Ok((route, secret))
}

// ---------------------------------------------------------------------------
// Resume token
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct ResumeToken([u8; RESUME_BYTES]);

impl ResumeToken {
    pub fn generate() -> Self {
        let mut b = [0u8; RESUME_BYTES];
        rand::thread_rng().fill_bytes(&mut b);
        ResumeToken(b)
    }
    pub fn as_b64(&self) -> String {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(self.0)
    }
    /// Relay'e giden doğrulayıcı: SHA-256(token) hex.
    pub fn verifier_hex(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.0);
        hex_encode(&h.finalize())
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex_encode(&h.finalize())
}

pub fn hex_encode(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push(H[(x >> 4) as usize] as char);
        s.push(H[(x & 15) as usize] as char);
    }
    s
}

pub fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    let val = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    for pair in bytes.chunks(2) {
        out.push((val(pair[0])? << 4) | val(pair[1])?);
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Dış relay protokolü (JSON text frame)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayClientMsg {
    CreateLobby {
        protocol_version: u32,
        resume_verifier: String,
    },
    ResumeLobby {
        protocol_version: u32,
        route: String,
        resume_token: String,
    },
    JoinLobby {
        protocol_version: u32,
        route: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RelayServerMsg {
    LobbyCreated { route: String },
    LobbyResumed { route: String },
    LobbyJoined { role: Role },
    PeerJoined { role: Role },
    PeerLeft { reason: String },
    Error { message: String },
}

// ---------------------------------------------------------------------------
// Uygulama protokolü (TLS içi)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub backend: String,
    pub detail: String,
    pub ready: bool,
}

/// Ajanın araç tarafındaki envanteri: hangi D-PDU sağlayıcıları, J2534 cihazları ve DoIP hedefi var.
/// Operatör, adaptör modunu buna göre seçer — tahmin etmez.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AgentCaps {
    pub os: String,
    pub bitness: String,
    pub pdu: Vec<PduCaps>,
    pub j2534: Vec<String>,
    pub doip_target: Option<String>,
    pub helper: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PduCaps {
    pub name: String,
    pub path: String,
    pub bitness: String,
    /// Bu süreçte yüklenebilir mi (bitlik uyuyor ve dosya var).
    pub loadable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppMsg {
    /// Kimlik doğrulama: nonce + TLS exporter'a bağlı HMAC kanıtı.
    SecureHello {
        protocol_version: u32,
        role: Role,
        name: String,
        nonce: String,
        proof: String,
    },
    /// İkinci tur: peer'in nonce'u görüldükten sonra gönderilen kanıt.
    AuthProof {
        role: Role,
        proof: String,
    },
    Ping {
        nonce: u64,
    },
    Pong {
        nonce: u64,
        path: String,
    },
    AgentDevices {
        devices: Vec<DeviceInfo>,
    },
    /// Uzak D-PDU: yerel proxy'den gelen tipli RPC zarfı (`UTR1` kodeği hex olarak).
    RpcCall {
        session_id: u64,
        request_id: u64,
        rpc_hex: String,
    },
    /// Ajan envanteri (kimlik doğrulamadan hemen sonra bir kez gönderilir).
    Caps { caps: AgentCaps },

    /// DoIP (ISO 13400-2) çerçevesi: operatör ↔ ajan arasında ham bayt olarak taşınır.
    DoipFrame { request_id: u64, frame_hex: String },

    /// J2534 PassThru çağrısı (`UTJ1` kodeği hex).
    J2534Call {
        session_id: u64,
        request_id: u64,
        rpc_hex: String,
    },
    /// J2534 yanıtı.
    J2534Reply {
        session_id: u64,
        request_id: u64,
        rpc_hex: String,
    },
    /// Uzak D-PDU yanıtı.
    RpcReply {
        session_id: u64,
        request_id: u64,
        rpc_hex: String,
    },
    UdsRequest {
        id: u64,
        payload_hex: String,
        timeout_ms: u32,
    },
    UdsResponse {
        id: u64,
        payload_hex: String,
        error: Option<String>,
    },
    Error {
        message: String,
    },
}

// ---------------------------------------------------------------------------
// Binary çerçeve
// ---------------------------------------------------------------------------

pub const FRAME_MAGIC: [u8; 4] = *b"UTP1";
const HEADER_LEN: usize = 4 + 4 + 8 + 1 + 2; // 19
pub const MAX_FRAME_BODY: usize = 8 * 1024 * 1024;
/// Küçük mesajlar en az bu boyuta dolgulanır (trafik analizini zorlaştırır).
pub const PAD_BUCKET: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub seq: u64,
    pub flags: u8,
    pub body: Vec<u8>,
}

impl Frame {
    pub fn encode(&self) -> Vec<u8> {
        let mut pad = 0usize;
        if self.body.len() < PAD_BUCKET {
            pad = PAD_BUCKET - self.body.len();
        }
        let payload_len = self.body.len() + pad;
        let mut out = Vec::with_capacity(HEADER_LEN + payload_len);
        out.extend_from_slice(&FRAME_MAGIC);
        out.extend_from_slice(&(payload_len as u32).to_be_bytes());
        out.extend_from_slice(&self.seq.to_be_bytes());
        out.push(self.flags);
        out.extend_from_slice(&(pad as u16).to_be_bytes());
        out.extend_from_slice(&self.body);
        if pad > 0 {
            let mut rnd = vec![0u8; pad];
            rand::thread_rng().fill_bytes(&mut rnd);
            out.extend_from_slice(&rnd);
        }
        out
    }

    /// Tampondan bir çerçeve çözer; yetersiz veri varsa `Ok(None)` (tampon korunur).
    pub fn try_decode(buf: &mut Vec<u8>) -> Result<Option<Frame>, ProtoError> {
        if buf.len() < HEADER_LEN {
            return Ok(None);
        }
        if buf[..4] != FRAME_MAGIC {
            return Err(ProtoError::BadMagic);
        }
        let payload_len = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
        if payload_len > MAX_FRAME_BODY + PAD_BUCKET {
            return Err(ProtoError::FrameTooLarge(payload_len));
        }
        let total = HEADER_LEN + payload_len;
        if buf.len() < total {
            return Ok(None);
        }
        let seq = u64::from_be_bytes(buf[8..16].try_into().unwrap());
        let flags = buf[16];
        let pad = u16::from_be_bytes([buf[17], buf[18]]) as usize;
        if pad > payload_len {
            return Err(ProtoError::BadPadding);
        }
        let body = buf[HEADER_LEN..HEADER_LEN + payload_len - pad].to_vec();
        buf.drain(..total);
        Ok(Some(Frame { seq, flags, body }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_roundtrip() {
        let r = Route::generate();
        assert_eq!(r.as_str().len(), ROUTE_LEN);
        assert_eq!(Route::parse(r.as_str()).unwrap(), r);
        assert!(Route::parse("ABC").is_err());
        assert!(Route::parse("ABCDE1234I").is_err());
    }

    #[test]
    fn pairing_code_roundtrip() {
        let r = Route::generate();
        let s = PairingSecret::generate();
        let code = format_pairing_code(&r, &s);
        let (r2, s2) = parse_pairing_code(&code).unwrap();
        assert_eq!(r, r2);
        assert_eq!(s.as_bytes(), s2.as_bytes());
        // boşluk/tire toleransı
        let messy = code.replace('-', " ");
        assert!(parse_pairing_code(&messy).is_ok());
    }

    #[test]
    fn frame_roundtrip_and_padding() {
        let f = Frame { seq: 7, flags: 1, body: b"merhaba".to_vec() };
        let enc = f.encode();
        assert!(enc.len() >= HEADER_LEN + PAD_BUCKET);
        let mut buf = enc.clone();
        let got = Frame::try_decode(&mut buf).unwrap().unwrap();
        assert_eq!(got, f);
        assert!(buf.is_empty());
    }

    #[test]
    fn frame_partial_and_bad_magic() {
        let f = Frame { seq: 1, flags: 0, body: vec![1, 2, 3] };
        let enc = f.encode();
        let mut buf = enc[..enc.len() - 10].to_vec();
        assert!(Frame::try_decode(&mut buf).unwrap().is_none());
        buf.extend_from_slice(&enc[enc.len() - 10..]);
        assert_eq!(Frame::try_decode(&mut buf).unwrap().unwrap(), f);

        // 19 baytlık geçerli uzunlukta ama sihirli baytları bozuk
        let mut bad = b"XXXX".to_vec();
        bad.extend_from_slice(&[0u8; 15]);
        assert_eq!(Frame::try_decode(&mut bad).unwrap_err(), ProtoError::BadMagic);
    }

    #[test]
    fn app_msg_roundtrip() {
        let m = AppMsg::UdsRequest { id: 5, payload_hex: "22F190".into(), timeout_ms: 2000 };
        let js = serde_json::to_string(&m).unwrap();
        assert!(js.contains("\"type\":\"uds_request\""));
        let back: AppMsg = serde_json::from_str(&js).unwrap();
        matches!(back, AppMsg::UdsRequest { id: 5, .. });
    }

    #[test]
    fn relay_msg_roundtrip() {
        let m = RelayClientMsg::JoinLobby { protocol_version: RELAY_PROTOCOL_VERSION, route: "ABCDEFGHJK".into() };
        let js = serde_json::to_string(&m).unwrap();
        assert!(js.contains("join_lobby"));
        let back: RelayClientMsg = serde_json::from_str(&js).unwrap();
        matches!(back, RelayClientMsg::JoinLobby { .. });
    }

    #[test]
    fn resume_verifier_is_sha256() {
        let t = ResumeToken::generate();
        assert_eq!(t.verifier_hex().len(), 64);
    }
}
