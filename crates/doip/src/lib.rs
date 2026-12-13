//! ISO 13400-2 (DoIP) çerçeve kodeği — operatör tarafında sanal DoIP varlığı,
//! ajan tarafında araçtaki gerçek DoIP geçidine köprü için.
//!
//! Yalnız taşıma katmanı: 8 baytlık başlık (`02 FD | tip u16 | uzunluk u32`) ve
//! kullandığımız yük tipleri. ODIS/ISTA doğrudan bu soketi görür.

use serde::{Deserialize, Serialize};

pub const DOIP_PORT: u16 = 13400;
pub const PROTOCOL_VERSION: u8 = 0x02;
pub const INVERSE_VERSION: u8 = 0xFD;
pub const HEADER_LEN: usize = 8;
pub const MAX_PAYLOAD: usize = 16 * 1024 * 1024;

/// Yük tipleri (ISO 13400-2 Tablo 12).
pub mod pt {
    pub const GENERIC_NACK: u16 = 0x0000;
    pub const VEHICLE_ID_REQUEST: u16 = 0x0001;
    pub const VEHICLE_ID_RESPONSE: u16 = 0x0002;
    pub const VEHICLE_ANNOUNCEMENT: u16 = 0x0004;
    pub const ROUTING_ACTIVATION_REQUEST: u16 = 0x0005;
    pub const ROUTING_ACTIVATION_RESPONSE: u16 = 0x0006;
    pub const ALIVE_CHECK_REQUEST: u16 = 0x0007;
    pub const ALIVE_CHECK_RESPONSE: u16 = 0x0008;
    pub const ENTITY_STATUS_REQUEST: u16 = 0x4001;
    pub const ENTITY_STATUS_RESPONSE: u16 = 0x4002;
    pub const DIAGNOSTIC_MESSAGE: u16 = 0x8001;
    pub const DIAGNOSTIC_ACK: u16 = 0x8002;
    pub const DIAGNOSTIC_NACK: u16 = 0x8003;
}

/// Yönlendirme aktivasyonu yanıt kodları.
pub mod ra {
    pub const UNKNOWN_SOURCE: u8 = 0x00;
    pub const ALL_SOCKETS_BUSY: u8 = 0x01;
    pub const WRONG_SOURCE: u8 = 0x02;
    pub const ALREADY_ACTIVE: u8 = 0x03;
    pub const MISSING_AUTH: u8 = 0x04;
    pub const REJECTED_CONFIRMATION: u8 = 0x05;
    pub const UNSUPPORTED_ACTIVATION_TYPE: u8 = 0x06;
    pub const SUCCESS: u8 = 0x10;
}

/// Tanı mesajı olumsuz onay kodları.
pub mod nack {
    pub const INCORRECT_PATTERN: u8 = 0x01;
    pub const UNKNOWN_TARGET: u8 = 0x03;
    pub const MESSAGE_TOO_LARGE: u8 = 0x04;
    pub const OUT_OF_MEMORY: u8 = 0x05;
    pub const TARGET_UNREACHABLE: u8 = 0x06;
    pub const UNKNOWN_NETWORK: u8 = 0x07;
    pub const TRANSPORT_ERROR: u8 = 0x08;
}

/// Tanı mesajı olumlu onay kodları.
pub mod ack {
    pub const ACK: u8 = 0x00;
    pub const NACK_INVALID_SOURCE: u8 = 0x02;
    pub const NACK_UNKNOWN_TARGET: u8 = 0x03;
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DoipError {
    #[error("tampon kısa: {0} bayt")]
    Short(usize),
    #[error("protokol sürümü hatalı: 0x{0:02X}/0x{1:02X}")]
    Version(u8, u8),
    #[error("yük çok büyük: {0} bayt")]
    TooLarge(usize),
    #[error("uzunluk tutarsız: başlık {0}, tampon {1}")]
    Length(usize, usize),
    #[error("yük kısa: tip 0x{0:04X} en az {1} bayt ister")]
    Payload(u16, usize),
}

/// Ham DoIP çerçevesi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    pub payload_type: u16,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(payload_type: u16, payload: Vec<u8>) -> Self {
        Self { payload_type, payload }
    }

    pub fn encode(&self) -> Result<Vec<u8>, DoipError> {
        if self.payload.len() > MAX_PAYLOAD {
            return Err(DoipError::TooLarge(self.payload.len()));
        }
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len());
        out.push(PROTOCOL_VERSION);
        out.push(INVERSE_VERSION);
        out.extend_from_slice(&self.payload_type.to_be_bytes());
        out.extend_from_slice(&(self.payload.len() as u32).to_be_bytes());
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    /// Tampondan bir çerçeve çözer; tüketilen bayt sayısını da döndürür.
    pub fn decode(buf: &[u8]) -> Result<(Self, usize), DoipError> {
        if buf.len() < HEADER_LEN {
            return Err(DoipError::Short(buf.len()));
        }
        if buf[0] != PROTOCOL_VERSION || buf[1] != INVERSE_VERSION {
            return Err(DoipError::Version(buf[0], buf[1]));
        }
        let payload_type = u16::from_be_bytes([buf[2], buf[3]]);
        let len = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
        if len > MAX_PAYLOAD {
            return Err(DoipError::TooLarge(len));
        }
        if buf.len() < HEADER_LEN + len {
            return Err(DoipError::Length(len, buf.len() - HEADER_LEN));
        }
        Ok((
            Frame::new(payload_type, buf[HEADER_LEN..HEADER_LEN + len].to_vec()),
            HEADER_LEN + len,
        ))
    }
}

// ---------------------------------------------------------------------------
// Yük tipleri
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingActivationRequest {
    pub source_address: u16,
    pub activation_type: u8,
    pub iso_reserved: u32,
    /// 11 baytlık (ISO 2012+) biçimde OEM alanı bulunur.
    pub oem: Option<u32>,
}

impl RoutingActivationRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(11);
        v.extend_from_slice(&self.source_address.to_be_bytes());
        v.push(self.activation_type);
        v.extend_from_slice(&self.iso_reserved.to_be_bytes());
        if let Some(oem) = self.oem {
            v.extend_from_slice(&oem.to_be_bytes());
        }
        v
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DoipError> {
        if payload.len() < 7 {
            return Err(DoipError::Payload(pt::ROUTING_ACTIVATION_REQUEST, 7));
        }
        let source_address = u16::from_be_bytes([payload[0], payload[1]]);
        let activation_type = payload[2];
        let iso_reserved = u32::from_be_bytes([payload[3], payload[4], payload[5], payload[6]]);
        let oem = if payload.len() >= 11 {
            Some(u32::from_be_bytes([payload[7], payload[8], payload[9], payload[10]]))
        } else {
            None
        };
        Ok(Self { source_address, activation_type, iso_reserved, oem })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingActivationResponse {
    pub tester_address: u16,
    pub entity_address: u16,
    pub response_code: u8,
    pub iso_reserved: u32,
    pub oem: Option<u32>,
}

impl RoutingActivationResponse {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(11);
        v.extend_from_slice(&self.tester_address.to_be_bytes());
        v.extend_from_slice(&self.entity_address.to_be_bytes());
        v.push(self.response_code);
        v.extend_from_slice(&self.iso_reserved.to_be_bytes());
        if let Some(oem) = self.oem {
            v.extend_from_slice(&oem.to_be_bytes());
        }
        v
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DoipError> {
        if payload.len() < 9 {
            return Err(DoipError::Payload(pt::ROUTING_ACTIVATION_RESPONSE, 9));
        }
        Ok(Self {
            tester_address: u16::from_be_bytes([payload[0], payload[1]]),
            entity_address: u16::from_be_bytes([payload[2], payload[3]]),
            response_code: payload[4],
            iso_reserved: u32::from_be_bytes([payload[5], payload[6], payload[7], payload[8]]),
            oem: if payload.len() >= 13 {
                Some(u32::from_be_bytes([payload[9], payload[10], payload[11], payload[12]]))
            } else {
                None
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagMessage {
    pub source_address: u16,
    pub target_address: u16,
    pub user_data: Vec<u8>,
}

impl DiagMessage {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(4 + self.user_data.len());
        v.extend_from_slice(&self.source_address.to_be_bytes());
        v.extend_from_slice(&self.target_address.to_be_bytes());
        v.extend_from_slice(&self.user_data);
        v
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DoipError> {
        if payload.len() < 4 {
            return Err(DoipError::Payload(pt::DIAGNOSTIC_MESSAGE, 4));
        }
        Ok(Self {
            source_address: u16::from_be_bytes([payload[0], payload[1]]),
            target_address: u16::from_be_bytes([payload[2], payload[3]]),
            user_data: payload[4..].to_vec(),
        })
    }
}

/// `0x8002` / `0x8003` — onay/olumsuz onay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagAck {
    pub source_address: u16,
    pub target_address: u16,
    pub code: u8,
}

impl DiagAck {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(5);
        v.extend_from_slice(&self.source_address.to_be_bytes());
        v.extend_from_slice(&self.target_address.to_be_bytes());
        v.push(self.code);
        v
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DoipError> {
        if payload.len() < 5 {
            return Err(DoipError::Payload(pt::DIAGNOSTIC_ACK, 5));
        }
        Ok(Self {
            source_address: u16::from_be_bytes([payload[0], payload[1]]),
            target_address: u16::from_be_bytes([payload[2], payload[3]]),
            code: payload[4],
        })
    }
}

/// `0x0004` (duyuru) / `0x0002` (yanıt) araç kimlik yükü — ISO 13400-2 §7.2:
/// VIN(17) + mantıksal adres(2) + EID(6) + GID(6) + further action(1) + sync status(1) = 33 bayt.
pub fn vehicle_identification(
    vin: &str,
    entity_address: u16,
    eid: [u8; 6],
    gid: [u8; 6],
    further_action: u8,
    sync_status: u8,
) -> Vec<u8> {
    let mut v = Vec::with_capacity(33);
    let mut padded = [0u8; 17];
    let vin_bytes = vin.as_bytes();
    let n = vin_bytes.len().min(17);
    padded[..n].copy_from_slice(&vin_bytes[..n]);
    v.extend_from_slice(&padded);
    v.extend_from_slice(&entity_address.to_be_bytes());
    v.extend_from_slice(&eid);
    v.extend_from_slice(&gid);
    v.push(further_action);
    v.push(sync_status);
    v
}

pub fn parse_vehicle_identification(payload: &[u8]) -> Option<(String, u16)> {
    if payload.len() < 19 {
        return None;
    }
    // VIN 17 baytlık alan: dolgu NUL veya boşluk olabilir.
    let vin = String::from_utf8_lossy(&payload[..17])
        .trim_end_matches(|c: char| c == '\0' || c.is_whitespace())
        .to_string();
    let entity = u16::from_be_bytes([payload[17], payload[18]]);
    Some((vin, entity))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_roundtrip() {
        let f = Frame::new(pt::ALIVE_CHECK_REQUEST, vec![]);
        let raw = f.encode().unwrap();
        assert_eq!(raw.len(), HEADER_LEN);
        assert_eq!(&raw[..2], &[0x02, 0xFD]);
        let (back, used) = Frame::decode(&raw).unwrap();
        assert_eq!(back, f);
        assert_eq!(used, HEADER_LEN);
    }

    #[test]
    fn bad_version_rejected() {
        let mut raw = Frame::new(pt::DIAGNOSTIC_MESSAGE, vec![1, 2, 3, 4]).encode().unwrap();
        raw[1] = 0x00;
        assert!(matches!(Frame::decode(&raw), Err(DoipError::Version(_, _))));
    }

    #[test]
    fn short_and_long_lengths() {
        let raw = Frame::new(pt::DIAGNOSTIC_MESSAGE, vec![1, 2, 3, 4]).encode().unwrap();
        assert!(matches!(Frame::decode(&raw[..6]), Err(DoipError::Short(6))));
        assert!(matches!(Frame::decode(&raw[..10]), Err(DoipError::Length(4, 2))));
    }

    #[test]
    fn routing_activation_7_and_11() {
        let short = RoutingActivationRequest {
            source_address: 0x0E00,
            activation_type: 0x00,
            iso_reserved: 0,
            oem: None,
        };
        assert_eq!(RoutingActivationRequest::decode(&short.encode()).unwrap(), short);
        let long = RoutingActivationRequest { oem: Some(0x0102_0304), ..short.clone() };
        assert_eq!(RoutingActivationRequest::decode(&long.encode()).unwrap(), long);
    }

    #[test]
    fn routing_activation_response_fields() {
        let r = RoutingActivationResponse {
            tester_address: 0x0E00,
            entity_address: 0x0E80,
            response_code: ra::SUCCESS,
            iso_reserved: 0,
            oem: Some(0xDEAD_BEEF),
        };
        let back = RoutingActivationResponse::decode(&r.encode()).unwrap();
        assert_eq!(back, r);
        assert_eq!(back.response_code, 0x10);
    }

    #[test]
    fn diagnostic_message_roundtrip() {
        let m = DiagMessage {
            source_address: 0x0E00,
            target_address: 0xE400,
            user_data: vec![0x22, 0xF1, 0x90],
        };
        assert_eq!(DiagMessage::decode(&m.encode()).unwrap(), m);
    }

    #[test]
    fn vehicle_identification_payload() {
        // ISO 13400-2 §7.2: 33 bayt (VIN 17 + LA 2 + EID 6 + GID 6 + FA 1 + sync 1)
        let p = vehicle_identification(
            "WVWZZZ1JZXW000001",
            0x0E80,
            [1, 2, 3, 4, 5, 6],
            [7, 8, 9, 10, 11, 12],
            0x00,
            0x00,
        );
        assert_eq!(p.len(), 33);
        let (vin, entity) = parse_vehicle_identification(&p).unwrap();
        assert_eq!(vin, "WVWZZZ1JZXW000001");
        assert_eq!(entity, 0x0E80);
    }
}
