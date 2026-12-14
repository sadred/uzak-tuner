//! ISO 22900-2 (D-PDU API) RPC tipleri ve tel kodeği.
//!
//! Operatördeki proxy DLL ile araç tarafındaki ajan arasında taşınan tipli çağrılar.
//! Kodek: `UTR1` magic + sürüm + uzunluk + JSON gövde (u8/u16/u32 tabanlı alanlar JSON'da
//! sayı olarak taşınır; büyük byte dizileri base64'e çevrilmeden dizi olarak gider).
//!
//! Not: ISO 22900-2'de işaretçi içeren tüm yapılar (ComParam tabloları, event data,
//! primitive data) burada **owned** değerlere kopyalanır; ağdan işaretçi geçmez.

use serde::{Deserialize, Serialize};

pub mod j2534;
pub mod local;

pub const RPC_MAGIC: [u8; 4] = *b"UTR1";
pub const RPC_VERSION: u16 = 1;
/// Uygulama katmanı mesaj sınırı (referans ürün 8 MiB kullanıyor).
pub const MAX_RPC_BODY: usize = 8 * 1024 * 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RpcError {
    #[error("RPC sihirli baytları hatalı")]
    BadMagic,
    #[error("desteklenmeyen RPC sürümü: {0}")]
    BadVersion(u16),
    #[error("RPC gövdesi çok büyük: {0}")]
    TooLarge(usize),
    #[error("RPC gövdesi çözülemedi")]
    BadBody,
}

// ---------------------------------------------------------------------------
// ISO 22900-2 temel tipleri (owned)
// ---------------------------------------------------------------------------

pub type PduHandle = u32;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleData {
    pub module_type_id: u32,
    pub vendor_name: String,
    pub module_name: String,
    pub version: String,
    pub serial_number: Option<String>,
    /// VAS6154A için 0x0E; MDF'deki `<ID>3</ID>` ile karıştırılmamalı.
    pub vci_serial: Option<String>,
    /// Vendor'ın verdiği gerçek modül tutamacı (hMod). ISO çağrılarında bu kullanılmalı.
    #[serde(default)]
    pub h_mod: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionData {
    pub hardware_version: String,
    pub firmware_version: String,
    pub serial_number: String,
    pub hardware_serial: String,
    pub standard_version: String,
    pub mvci_part1: String,
    pub mvci_part2: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceIds {
    pub ids: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceStatus {
    pub resource_id: u32,
    pub status: u32,
    pub vci_free: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UniqueResponseEntry {
    pub key: String,
    pub value: Vec<u8>,
}

/// ComParam değeri — ISO 22900-2'deki tipli birleşim.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ParamValue {
    ByteArray { bytes: Vec<u8> },
    I32 { value: i32 },
    I64 { value: i64 },
    F64 { value: f64 },
    Str { value: String },
}

/// Yazma yönü ComParam: ad yerine vendor'ın sayısal kimliği taşınır (PDUSetComParam imzası).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComParamWrite {
    pub com_param_id: u32,
    pub data_type: u32,
    pub com_param_class: u32,
    pub value: ParamValue,
}

/// Tek ECU yanıt kimliği tablosu satırı.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UniqueRespEntry {
    pub unique_resp_id: u32,
    pub params: Vec<ComParamWrite>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComParam {
    pub cp_type: u32,
    pub name: String,
    pub value: ParamValue,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTiming {
    pub p2_ms: u32,
    pub p2_star_ms: u32,
    pub s_t_ms: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessTiming {
    pub idle_ms: u32,
    pub queue_ms: u32,
    pub retry: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoData {
    pub ioctl_id: u32,
    pub data: Vec<u8>,
}

/// Vendor olay kuyruğu elemanı. `handle`lar oturuma bağlıdır, RPC'de tekrar oynatılmaz.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    StartComPrimitive { primitive: PduHandle, result: u32 },
    StopComPrimitive { primitive: PduHandle, result: u32 },
    Completed { primitive: PduHandle, result: u32 },
    Changed { item: PduHandle },
    Unknown { item: PduHandle, raw: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComParamResult {
    pub name: String,
    /// Vendor'ın sayısal ComParam kimliği (proxy bunu çağırana yazar).
    #[serde(default)]
    pub com_param_id: u32,
    /// `T_PDU_PT` veri tipi.
    #[serde(default)]
    pub data_type: u32,
    #[serde(default)]
    pub com_param_class: u32,
    pub value: Option<ParamValue>,
    pub status: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectIdResult {
    pub name: String,
    pub object_id: Option<u32>,
    pub status: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResourceConflict {
    pub resource_id: u32,
    pub competitors: Vec<u32>,
}

/// Araç tarafı YAKIT/KL15 telemetrisi (ajan VCI'nin yanında örnekler).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TelemetrySample {
    pub vbatt_mv: i32,
    pub ignition_on: bool,
    pub sampled_ms: u64,
}

/// Uzak D-PDU RPC istek zarfı.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcEnvelope {
    pub session_id: u64,
    pub request_id: u64,
    pub payload: RpcCall,
}

/// Uzak D-PDU RPC yanıt zarfı (aynı kimlik alanları, farklı yük tipi).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcReplyEnvelope {
    pub session_id: u64,
    pub request_id: u64,
    pub payload: RpcReply,
}

/// İstemci (operatör) → ajan çağrıları. Adlar ISO 22900-2 fonksiyonlarıyla birebir.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum RpcCall {
    Construct { module_setup: String },
    Destruct,
    GetVersion,
    ModuleConnect { module: u32 },
    ModuleDisconnect { module: u32 },
    CreateComLogicalLink {
        resource_id: u32,
        com_params: Vec<ComParam>,
        /// Bağlantı kaynağı bilgisi (ISO PDU_RSC_DATA): vendor'a aynen geçirilir.
        #[serde(default)]
        bus_type_id: u32,
        #[serde(default)]
        protocol_id: u32,
        /// (DLC pin numarası, pin tipi) çiftleri.
        #[serde(default)]
        pins: Vec<(u32, u32)>,
    },
    DestroyComLogicalLink { link: PduHandle },
    Connect { link: PduHandle, timing: SessionTiming },
    Disconnect { link: PduHandle },
    GetStatus { handle: PduHandle },
    StartComPrimitive { link: PduHandle, cp_type: u32, data: Vec<u8>, timing: AccessTiming },
    CancelComPrimitive { primitive: PduHandle },
    GetEventItem { max_items: u32 },
    RegisterEventCallback { enable: bool },
    GetObjectId { table: String, name: String },
    GetModuleIds,
    GetResourceIds {
        module: u32,
        #[serde(default)]
        bus_type_id: u32,
        #[serde(default)]
        protocol_id: u32,
        #[serde(default)]
        pins: Vec<(u32, u32)>,
    },
    GetResourceStatus { resource_id: u32 },
    LockResource { resource_id: u32 },
    UnlockResource { resource_id: u32 },
    GetConflictingResources { resource_id: u32 },
    GetUniqueRespIdTable { link: PduHandle },
    SetUniqueRespIdTable { link: PduHandle, entries: Vec<UniqueRespEntry> },
    GetComParam { link: PduHandle, names: Vec<String> },
    SetComParam { link: PduHandle, params: Vec<ComParamWrite> },
    IoCtl { handle: PduHandle, io: IoData },
    GetLastError,
    GetTimestamp,
    DestroyItem { item: PduHandle },
    /// Yalnız telemetri/keşif için: araç tarafında VBATT/KL15 örnekle.
    Telemetry,
    /// DoIP (RPC v2): araç tarafında VIN/IP ile araç kimliği ara.
    DoipIdentify { vin: Option<String>, ip: Option<String> },
}

/// Ajan → operatör yanıtları.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum RpcReply {
    Ok,
    Status { status: u32 },
    Version { data: VersionData },
    ModuleData { data: ModuleData },
    ModuleIds { ids: Vec<u32> },
    ResourceIds { data: ResourceIds },
    ResourceStatus { data: ResourceStatus },
    Handle { handle: PduHandle },
    Events { events: Vec<Event> },
    /// ComPrimitive bitti: yanıt baytları + tanıtıcı (GetEventItem bunu döndürür).
    ComPrimitiveDone {
        primitive: PduHandle,
        result: u32,
        data: Vec<u8>,
        timestamp_ms: u32,
    },
    ObjectId { data: ObjectIdResult },
    ComParams { params: Vec<ComParamResult> },
    UniqueRespIdTable { entries: Vec<UniqueRespEntry> },
    Conflicts { conflicts: Vec<ResourceConflict> },
    IoData { data: Vec<u8> },
    Error { code: u32, message: String },
    Telemetry { sample: TelemetrySample },
    DoipVehicles { vehicles: Vec<DoipVehicle> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoipVehicle {
    pub vin: String,
    pub eid: Option<String>,
    pub gid: Option<String>,
    pub logical_address: u16,
    pub ip: Option<String>,
    pub prefix_len: Option<u8>,
}

// ---------------------------------------------------------------------------
// Kodek
// ---------------------------------------------------------------------------

fn encode_body<T: Serialize>(value: &T) -> Result<Vec<u8>, RpcError> {
    let body = serde_json::to_vec(value).map_err(|_| RpcError::BadBody)?;
    if body.len() > MAX_RPC_BODY {
        return Err(RpcError::TooLarge(body.len()));
    }
    let mut out = Vec::with_capacity(10 + body.len());
    out.extend_from_slice(&RPC_MAGIC);
    out.extend_from_slice(&RPC_VERSION.to_be_bytes());
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

fn decode_body<T: serde::de::DeserializeOwned>(buf: &[u8]) -> Result<T, RpcError> {
    if buf.len() < 10 {
        return Err(RpcError::BadBody);
    }
    if buf[..4] != RPC_MAGIC {
        return Err(RpcError::BadMagic);
    }
    let ver = u16::from_be_bytes([buf[4], buf[5]]);
    if ver != RPC_VERSION {
        return Err(RpcError::BadVersion(ver));
    }
    let len = u32::from_be_bytes([buf[6], buf[7], buf[8], buf[9]]) as usize;
    if len > MAX_RPC_BODY {
        return Err(RpcError::TooLarge(len));
    }
    if buf.len() < 10 + len {
        return Err(RpcError::BadBody);
    }
    serde_json::from_slice(&buf[10..10 + len]).map_err(|_| RpcError::BadBody)
}

/// İstek zarfını kodekler.
pub fn encode(env: &RpcEnvelope) -> Result<Vec<u8>, RpcError> {
    encode_body(env)
}

/// İstek zarfını çözer.
pub fn decode(buf: &[u8]) -> Result<RpcEnvelope, RpcError> {
    decode_body(buf)
}

/// Yanıt zarfını kodekler.
pub fn encode_reply(env: &RpcReplyEnvelope) -> Result<Vec<u8>, RpcError> {
    encode_body(env)
}

/// Yanıt zarfını çözer.
pub fn decode_reply(buf: &[u8]) -> Result<RpcReplyEnvelope, RpcError> {
    decode_body(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(payload: RpcCall) -> RpcEnvelope {
        RpcEnvelope { session_id: 7, request_id: 11, payload }
    }

    #[test]
    fn roundtrip_with_bytes() {
        let e = env(RpcCall::StartComPrimitive {
            link: 3,
            cp_type: 0x0A,
            data: vec![0x22, 0xF1, 0x90],
            timing: AccessTiming { idle_ms: 0, queue_ms: 5000, retry: 0 },
        });
        let raw = encode(&e).unwrap();
        assert_eq!(&raw[..4], &RPC_MAGIC);
        assert_eq!(decode(&raw).unwrap(), e);
    }

    #[test]
    fn roundtrip_comparams_and_reply() {
        let e = env(RpcCall::SetComParam {
            link: 1,
            params: vec![
                ComParamWrite { com_param_id: 1, data_type: 0x105, com_param_class: 3, value: ParamValue::I32 { value: 0x7E0 } },
                ComParamWrite { com_param_id: 2, data_type: 0x107, com_param_class: 3, value: ParamValue::Str { value: "0x10".into() } },
            ],
        });
        let raw = encode(&e).unwrap();
        assert_eq!(decode(&raw).unwrap(), e);

        let reply = RpcReply::Telemetry {
            sample: TelemetrySample { vbatt_mv: 12_450, ignition_on: true, sampled_ms: 1_700_000_000_000 },
        };
        let js = serde_json::to_string(&reply).unwrap();
        assert!(js.contains("\"reply\":\"telemetry\""));
        let back: RpcReply = serde_json::from_str(&js).unwrap();
        assert_eq!(back, reply);
    }

    #[test]
    fn rejects_bad_magic_version_and_short_body() {
        let e = env(RpcCall::GetTimestamp);
        let raw = encode(&e).unwrap();

        let mut bad = raw.clone();
        bad[0] = b'X';
        assert_eq!(decode(&bad).unwrap_err(), RpcError::BadMagic);

        let mut bad = raw.clone();
        bad[5] = 9;
        assert_eq!(decode(&bad).unwrap_err(), RpcError::BadVersion(9));

        let short = &raw[..raw.len() - 1];
        assert_eq!(decode(short).unwrap_err(), RpcError::BadBody);
    }

    #[test]
    fn every_rpc_call_variant_roundtrips() {
        let calls = vec![
            RpcCall::Construct { module_setup: "mdf".into() },
            RpcCall::Destruct,
            RpcCall::GetVersion,
            RpcCall::ModuleConnect { module: 1 },
            RpcCall::ModuleDisconnect { module: 1 },
            RpcCall::CreateComLogicalLink {
                resource_id: 77,
                com_params: vec![],
                bus_type_id: 0,
                protocol_id: 0,
                pins: vec![],
            },
            RpcCall::DestroyComLogicalLink { link: 2 },
            RpcCall::Connect { link: 2, timing: SessionTiming { p2_ms: 50, p2_star_ms: 5000, s_t_ms: 5000 } },
            RpcCall::Disconnect { link: 2 },
            RpcCall::GetStatus { handle: 2 },
            RpcCall::CancelComPrimitive { primitive: 4 },
            RpcCall::GetEventItem { max_items: 32 },
            RpcCall::RegisterEventCallback { enable: true },
            RpcCall::GetObjectId { table: "cp".into(), name: "CP_CanPhysReqId".into() },
            RpcCall::GetModuleIds,
            RpcCall::GetResourceIds { module: 1, bus_type_id: 0, protocol_id: 0, pins: vec![] },
            RpcCall::GetResourceStatus { resource_id: 77 },
            RpcCall::LockResource { resource_id: 77 },
            RpcCall::UnlockResource { resource_id: 77 },
            RpcCall::GetConflictingResources { resource_id: 77 },
            RpcCall::GetUniqueRespIdTable { link: 2 },
            RpcCall::SetUniqueRespIdTable {
                link: 2,
                entries: vec![UniqueRespEntry {
                    unique_resp_id: 1,
                    params: vec![ComParamWrite {
                        com_param_id: 3,
                        data_type: 0x105,
                        com_param_class: 6,
                        value: ParamValue::I32 { value: 1 },
                    }],
                }],
            },
            RpcCall::GetComParam { link: 2, names: vec!["CP_CanPhysReqId".into()] },
            RpcCall::IoCtl { handle: 2, io: IoData { ioctl_id: 5, data: vec![0] } },
            RpcCall::GetLastError,
            RpcCall::GetTimestamp,
            RpcCall::DestroyItem { item: 4 },
            RpcCall::Telemetry,
            RpcCall::DoipIdentify { vin: Some("WVWZZZ1JZXW000001".into()), ip: None },
        ];
        for c in calls {
            let e = env(c.clone());
            let raw = encode(&e).unwrap();
            assert_eq!(decode(&raw).unwrap(), e, "varyant: {c:?}");
        }
    }
}
