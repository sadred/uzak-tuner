//! J2534 PassThru (04.04) RPC tipleri ve kodeği.
//!
//! Proxy DLL (`PassThru_Remote_*`) çağrıları bu zarfa çevirir; ajan tarafında gerçek vendor
//! PassThru DLL'i (veya sahte bir DLL) yüklenir. Taşıma, D-PDU ile aynı yerel soket (port 27900)
//! üzerinden farklı bir sihirli baytla (`UTJ1`) akar.

use serde::{Deserialize, Serialize};

pub const J2534_MAGIC: [u8; 4] = *b"UTJ1";
pub const J2534_VERSION: u16 = 1;
pub const MAX_J2534_BODY: usize = 4 * 1024 * 1024;
/// `PASSTHRU_MSG.Data` alanı (J2534 04.04).
pub const DATA_LEN: usize = 4128;

/// J2534 hata kodları (04.04).
pub mod err {
    pub const STATUS_NOERROR: u32 = 0x00;
    pub const ERR_NOT_SUPPORTED_ID: u32 = 0x01;
    pub const ERR_INVALID_CHANNEL_ID: u32 = 0x02;
    pub const ERR_INVALID_PROTOCOL_ID: u32 = 0x03;
    pub const ERR_NULL_PARAMETER: u32 = 0x04;
    pub const ERR_INVALID_IOCTL_VALUE: u32 = 0x05;
    pub const ERR_INVALID_FLAGS: u32 = 0x06;
    pub const ERR_FAILED: u32 = 0x07;
    pub const ERR_DEVICE_NOT_CONNECTED: u32 = 0x08;
    pub const ERR_TIMEOUT: u32 = 0x09;
    pub const ERR_INVALID_MSG: u32 = 0x0A;
    pub const ERR_BUFFER_EMPTY: u32 = 0x10;
    pub const ERR_BUFFER_FULL: u32 = 0x11;
}

/// J2534 protokol kimlikleri (04.04).
pub mod proto {
    pub const J1850VPW: u32 = 0x01;
    pub const J1850PWM: u32 = 0x02;
    pub const ISO9141: u32 = 0x03;
    pub const ISO14230: u32 = 0x04;
    pub const CAN: u32 = 0x05;
    pub const ISO15765: u32 = 0x06;
}

/// IOCTL kimlikleri (kullandığımız alt küme).
pub mod ioctl {
    pub const GET_CONFIG: u32 = 0x01;
    pub const SET_CONFIG: u32 = 0x02;
    pub const READ_VBATT: u32 = 0x03;
    pub const CLEAR_TX_BUFFER: u32 = 0x08;
    pub const CLEAR_RX_BUFFER: u32 = 0x09;
    pub const CLEAR_PERIODIC_MSGS: u32 = 0x0A;
}

/// `PASSTHRU_MSG` — ağa yalnız owned değerler gider (dizi kopyalanır).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Msg {
    pub protocol_id: u32,
    pub rx_status: u32,
    pub tx_flags: u32,
    pub timestamp: u32,
    pub extra_data_index: u32,
    pub data: Vec<u8>,
}

impl Default for Msg {
    fn default() -> Self {
        Self {
            protocol_id: 0,
            rx_status: 0,
            tx_flags: 0,
            timestamp: 0,
            extra_data_index: 0,
            data: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct J2534Envelope {
    pub session_id: u64,
    pub request_id: u64,
    pub payload: J2534Call,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct J2534ReplyEnvelope {
    pub session_id: u64,
    pub request_id: u64,
    pub payload: J2534Reply,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum J2534Call {
    Open { name: String },
    Close { device_id: u32 },
    Connect { device_id: u32, protocol_id: u32, flags: u32, baud_rate: u32 },
    Disconnect { channel_id: u32 },
    ReadMsgs { channel_id: u32, max_msgs: u32, timeout_ms: u32 },
    WriteMsgs { channel_id: u32, msg: Msg, timeout_ms: u32 },
    StartMsgFilter { channel_id: u32, filter_type: u32, mask: Msg, pattern: Msg, flow_control: Msg },
    StopMsgFilter { channel_id: u32, filter_id: u32 },
    StartPeriodicMsg { channel_id: u32, msg: Msg, interval_ms: u32 },
    StopPeriodicMsg { channel_id: u32, msg_id: u32 },
    SetProgrammingVoltage { device_id: u32, pin: u32, voltage_mv: u32 },
    Ioctl { channel_id: u32, ioctl_id: u32, input: Vec<u8> },
    ReadVersion { device_id: u32 },
    GetLastError,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum J2534Reply {
    Ok,
    DeviceId { device_id: u32 },
    ChannelId { channel_id: u32 },
    Msgs { msgs: Vec<Msg> },
    FilterId { filter_id: u32 },
    MsgId { msg_id: u32 },
    Version { firmware: String, dll: String, api: String },
    IoctlData { data: Vec<u8> },
    Error { code: u32, message: String },
}

// ---------------------------------------------------------------------------
// Kodek (D-PDU ile aynı çerçeve biçimi, farklı sihirli bayt)
// ---------------------------------------------------------------------------

fn encode_body<T: Serialize>(value: &T) -> Result<Vec<u8>, &'static str> {
    let body = serde_json::to_vec(value).map_err(|_| "kodlama hatası")?;
    if body.len() > MAX_J2534_BODY {
        return Err("gövde çok büyük");
    }
    let mut out = Vec::with_capacity(10 + body.len());
    out.extend_from_slice(&J2534_MAGIC);
    out.extend_from_slice(&J2534_VERSION.to_be_bytes());
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

fn decode_body<T: serde::de::DeserializeOwned>(buf: &[u8]) -> Result<T, &'static str> {
    if buf.len() < 10 || buf[..4] != J2534_MAGIC {
        return Err("geçersiz çerçeve");
    }
    let ver = u16::from_be_bytes([buf[4], buf[5]]);
    if ver != J2534_VERSION {
        return Err("sürüm uyuşmuyor");
    }
    let len = u32::from_be_bytes([buf[6], buf[7], buf[8], buf[9]]) as usize;
    if len > MAX_J2534_BODY || buf.len() < 10 + len {
        return Err("gövde tutarsız");
    }
    serde_json::from_slice(&buf[10..10 + len]).map_err(|_| "gövde çözülemedi")
}

pub fn encode(env: &J2534Envelope) -> Result<Vec<u8>, &'static str> {
    encode_body(env)
}

pub fn decode(buf: &[u8]) -> Result<J2534Envelope, &'static str> {
    decode_body(buf)
}

pub fn encode_reply(env: &J2534ReplyEnvelope) -> Result<Vec<u8>, &'static str> {
    encode_body(env)
}

pub fn decode_reply(buf: &[u8]) -> Result<J2534ReplyEnvelope, &'static str> {
    decode_body(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_roundtrip() {
        let env = J2534Envelope {
            session_id: 3,
            request_id: 9,
            payload: J2534Call::WriteMsgs {
                channel_id: 1,
                msg: Msg { protocol_id: proto::ISO15765, data: vec![0x02, 0x22, 0xF1, 0x90, 0, 0, 0, 0], ..Default::default() },
                timeout_ms: 1000,
            },
        };
        let raw = encode(&env).unwrap();
        assert_eq!(&raw[..4], &J2534_MAGIC);
        assert_eq!(decode(&raw).unwrap(), env);
    }

    #[test]
    fn reply_roundtrip_and_errors() {
        let reply = J2534Reply::Msgs {
            msgs: vec![Msg { protocol_id: proto::ISO15765, data: vec![0x07, 0x62, 0xF1, 0x90], ..Default::default() }],
        };
        let env = J2534ReplyEnvelope { session_id: 1, request_id: 2, payload: reply };
        let raw = encode_reply(&env).unwrap();
        assert_eq!(decode_reply(&raw).unwrap(), env);

        assert!(decode_reply(&raw[..5]).is_err());
        let mut bad = raw.clone();
        bad[0] = b'X';
        assert!(decode_reply(&bad).is_err());
    }
}
