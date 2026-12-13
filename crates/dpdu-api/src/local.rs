//! Yerel (loopback) RPC taşıması — proxy DLL ile operator süreci arasındaki sözleşme.
//!
//! Çerçeve: 4 bayt büyük-endian uzunluk + `UTR1` zarf gövdesi. Bağlantı, çağıran thread
//! başına kalıcıdır (referans üründe `127.0.0.1:27900`). Bloklayan (sync) API — DLL içinden
//! doğrudan çağrılabilir.

use crate::{decode, decode_reply, encode, encode_reply, RpcEnvelope, RpcError, RpcReplyEnvelope};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub const DEFAULT_LOCAL_ADDR: &str = "127.0.0.1:27900";
pub const MAX_LOCAL_MESSAGE: usize = 8 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum LocalError {
    #[error("yerel RPC soketi: {0}")]
    Io(#[from] std::io::Error),
    #[error("RPC kodeği: {0}")]
    Rpc(#[from] RpcError),
    #[error("istek kimliği uyuşmuyor (beklenen {expected}, gelen {got})")]
    IdMismatch { expected: u64, got: u64 },
    #[error("mesaj çok büyük: {0} bayt")]
    TooLarge(usize),
}

/// Yerel operatöre bağlı, istek/yanıt eşlemesini yapan bloklayan istemci.
pub struct LocalClient {
    stream: TcpStream,
    next_request_id: u64,
    session_id: u64,
}

impl LocalClient {
    pub fn connect(addr: &str) -> Result<Self, LocalError> {
        let stream = TcpStream::connect(addr)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(Duration::from_secs(60)))?;
        stream.set_write_timeout(Some(Duration::from_secs(60)))?;
        // Oturum kimliği: bağlantı başına rastgele (vendor oturumu ile karışmasın).
        let session_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros() as u64)
            .unwrap_or(1);
        Ok(Self { stream, next_request_id: 0, session_id })
    }

    /// Sıradaki istek kimliğini üretir (proxy DLL her çağrıda bir tane alır).
    pub fn next_id(&mut self) -> u64 {
        self.next_request_id += 1;
        self.next_request_id
    }

    pub fn session_id(&self) -> u64 {
        self.session_id
    }

    /// Zarfı gönderir ve eşleşen yanıtı döner.
    pub fn call(&mut self, env: &RpcEnvelope) -> Result<RpcReplyEnvelope, LocalError> {
        write_envelope(&mut self.stream, env)?;
        let reply = read_reply(&mut self.stream)?;
        if reply.request_id != env.request_id || reply.session_id != env.session_id {
            return Err(LocalError::IdMismatch {
                expected: env.request_id,
                got: reply.request_id,
            });
        }
        Ok(reply)
    }
}

/// Ham gövdeyi (4 bayt uzunluk + gövde) yazar — D-PDU ve J2534 zarfları aynı çerçeveyi kullanır.
pub fn write_raw<W: Write>(w: &mut W, body: &[u8]) -> Result<(), LocalError> {
    if body.len() > MAX_LOCAL_MESSAGE {
        return Err(LocalError::TooLarge(body.len()));
    }
    w.write_all(&(body.len() as u32).to_be_bytes())?;
    w.write_all(body)?;
    w.flush()?;
    Ok(())
}

/// Ham gövdeyi okur (4 bayt uzunluk + gövde).
pub fn read_raw<R: Read>(r: &mut R) -> Result<Vec<u8>, LocalError> {
    let mut len_buf = [0u8; 4];
    r.read_exact(&mut len_buf)?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_LOCAL_MESSAGE {
        return Err(LocalError::TooLarge(len));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    Ok(body)
}

pub fn write_envelope<W: Write>(w: &mut W, env: &RpcEnvelope) -> Result<(), LocalError> {
    let body = encode(env)?;
    write_raw(w, &body)
}

pub fn write_reply<W: Write>(w: &mut W, env: &RpcReplyEnvelope) -> Result<(), LocalError> {
    let body = encode_reply(env)?;
    write_raw(w, &body)
}

pub fn read_reply<R: Read>(r: &mut R) -> Result<RpcReplyEnvelope, LocalError> {
    let body = read_raw(r)?;
    Ok(decode_reply(&body)?)
}

pub fn read_envelope<R: Read>(r: &mut R) -> Result<RpcEnvelope, LocalError> {
    let body = read_raw(r)?;
    Ok(decode(&body)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RpcCall, RpcReply};

    fn env(req: u64, call: RpcCall) -> RpcEnvelope {
        RpcEnvelope { session_id: 42, request_id: req, payload: call }
    }

    #[test]
    fn local_roundtrip_over_tcp() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();

        // Sahte operatör: bir istek oku, GetVersion yanıtı dön.
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let req = read_envelope(&mut sock).unwrap();
            assert!(matches!(req.payload, RpcCall::GetVersion));
            let reply = RpcReplyEnvelope {
                session_id: req.session_id,
                request_id: req.request_id,
                payload: RpcReply::Version {
                    data: crate::VersionData {
                        hardware_version: "1.0".into(),
                        firmware_version: "2.0".into(),
                        ..Default::default()
                    },
                },
            };
            write_reply(&mut sock, &reply).unwrap();
        });

        let mut client = LocalClient::connect(&addr).unwrap();
        let id = client.next_id();
        let out = client.call(&env(id, RpcCall::GetVersion)).unwrap();
        match out.payload {
            RpcReply::Version { data } => assert_eq!(data.firmware_version, "2.0"),
            other => panic!("beklenmeyen: {other:?}"),
        }
        server.join().unwrap();
    }

    #[test]
    fn mismatched_request_id_is_rejected() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let req = read_envelope(&mut sock).unwrap();
            let bad = RpcReplyEnvelope {
                session_id: req.session_id,
                request_id: req.request_id + 99,
                payload: RpcReply::Ok,
            };
            write_reply(&mut sock, &bad).unwrap();
        });

        let mut client = LocalClient::connect(&addr).unwrap();
        let id = client.next_id();
        let err = client.call(&env(id, RpcCall::GetTimestamp)).unwrap_err();
        assert!(matches!(err, LocalError::IdMismatch { .. }));
    }
}
