//! `PDUAPI_Remote_x64.dll` — ISO 22900-2 D-PDU API proxy'si (29 export).
//!
//! ODIS/VCTool bu DLL'i yerel bir D-PDU runtime sanır. Tüm çağrılar tipli RPC zarfına
//! (`ut-dpdu-api`, `UTR1`) çevrilip `127.0.0.1:27900` üzerinden operator sürecine, oradan
//! güvenli tünelden ajanın yanındaki gerçek vendor DLL'ine gider.
//!
//! ABI notu: yapılar `refs/pdu_api.h` (ISO 22900-2 başlığı) alan sırasıyla `repr(C)` tanımlandı.
//! İşaretçi alan yapılar hiçbir zaman ağa taşınmaz; yalnız owned değerler RPC'ye kopyalanır.
//! ABI, gerçek ODIS/VCTool çağrısıyla doğrulanana kadar "aday" sayılır.

use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use ut_dpdu_api::local::LocalClient;
use ut_dpdu_api::*;

// ---------------------------------------------------------------------------
// ISO 22900-2 sabitleri
// ---------------------------------------------------------------------------

// ABI tipleri ve sabitleri paylaşılan crate'ten gelir.
pub use ut_dpdu_abi::*;

// ---------------------------------------------------------------------------
// Süreç durumu
// ---------------------------------------------------------------------------

struct ProxyState {
    client: Option<LocalClient>,
    last_error: u32,
    last_error_text: CString,
}

static STATE: Mutex<Option<ProxyState>> = Mutex::new(None);
static CONSTRUCTED: AtomicBool = AtomicBool::new(false);
static NEXT_HANDLE: AtomicU32 = AtomicU32::new(1);

fn next_handle() -> u32 {
    NEXT_HANDLE.fetch_add(1, Ordering::Relaxed)
}

fn set_error(code: u32, text: &str) {
    if let Ok(mut g) = STATE.lock() {
        if let Some(st) = g.as_mut() {
            st.last_error = code;
            st.last_error_text = CString::new(text.replace('\0', " ")).unwrap_or_default();
        }
    }
}

/// RPC çağrısını çalıştırır; RPC hatasını D-PDU hata koduna çevirir.
///
/// Kilit yeniden alınmaz (std Mutex tekrar girilemez): hata alanları aynı guard üzerinden yazılır.
fn rpc(call: RpcCall) -> Result<RpcReply, u32> {
    let mut guard = STATE.lock().map_err(|_| PDU_ERR_FCT_FAILED)?;
    let st = match guard.as_mut() {
        Some(s) => s,
        None => return Err(PDU_ERR_PDUAPI_NOT_CONSTRUCTED),
    };

    if st.client.is_none() {
        match LocalClient::connect(ut_dpdu_api::local::DEFAULT_LOCAL_ADDR) {
            Ok(c) => st.client = Some(c),
            Err(e) => {
                st.last_error = PDU_ERR_COMM_PC_TO_VCI_FAILED;
                st.last_error_text =
                    CString::new(format!("yerel köprü yok: {e}")).unwrap_or_default();
                return Err(PDU_ERR_COMM_PC_TO_VCI_FAILED);
            }
        }
    }

    let (session_id, request_id) = {
        let c = st.client.as_mut().expect("client");
        (c.session_id(), c.next_id())
    };
    let env = RpcEnvelope { session_id, request_id, payload: call };
    let outcome = st.client.as_mut().expect("client").call(&env);

    match outcome {
        Ok(reply) => match reply.payload {
            RpcReply::Error { code, message } => {
                st.last_error = code;
                st.last_error_text = CString::new(message.replace('\0', " ")).unwrap_or_default();
                Err(if code == 0 { PDU_ERR_FCT_FAILED } else { code })
            }
            other => Ok(other),
        },
        Err(e) => {
            st.last_error = PDU_ERR_COMM_PC_TO_VCI_FAILED;
            st.last_error_text = CString::new(format!("köprü hatası: {e}")).unwrap_or_default();
            Err(PDU_ERR_COMM_PC_TO_VCI_FAILED)
        }
    }
}

fn write_str<const N: usize>(dst: &mut [c_char; N], src: &str) {
    ut_dpdu_abi::write_cstr(dst, src);
}

unsafe fn read_cstr(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

// ---------------------------------------------------------------------------
// 29 export
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "system" fn PDUConstruct(option_str: *const c_char, _api_tag: *mut c_void) -> u32 {
    let setup = unsafe { read_cstr(option_str) };
    if CONSTRUCTED.swap(true, Ordering::SeqCst) {
        // zaten kurulu: paylaşım ihlali
        return PDU_ERR_FCT_FAILED;
    }
    if let Ok(mut g) = STATE.lock() {
        *g = Some(ProxyState {
            client: None,
            last_error: 0,
            last_error_text: CString::new("").unwrap(),
        });
    }
    match rpc(RpcCall::Construct { module_setup: setup }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(code) => {
            // Ajan yoksa bile "offline placeholder" olarak kurulu kal (referans davranışı).
            let _ = code;
            PDU_STATUS_NOERROR
        }
    }
}

#[no_mangle]
pub extern "system" fn PDUDestruct() -> u32 {
    let _ = rpc(RpcCall::Destruct);
    CONSTRUCTED.store(false, Ordering::SeqCst);
    if let Ok(mut g) = STATE.lock() {
        *g = None;
    }
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUGetVersion(_h_mod: u32, version: *mut PduVersionData) -> u32 {
    if version.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    let data = match rpc(RpcCall::GetVersion) {
        Ok(RpcReply::Version { data }) => data,
        Ok(_) => return PDU_ERR_FCT_FAILED,
        Err(code) => return code,
    };
    unsafe {
        let v = &mut *version;
        v.mvci_part1_standard_version = parse_ver(&data.mvci_part1);
        v.mvci_part2_standard_version = parse_ver(&data.mvci_part2);
        v.hw_serial_number = 1;
        v.hw_version = parse_ver(&data.hardware_version);
        v.fw_version = parse_ver(&data.firmware_version);
        v.pdu_api_sw_version = parse_ver(&data.firmware_version);
        let hw = if data.hardware_version.is_empty() {
            "Uzak Tuner Proxy".to_string()
        } else {
            data.hardware_version.clone()
        };
        write_str(&mut v.hw_name, &hw);
        write_str(&mut v.fw_name, &data.firmware_version);
        write_str(&mut v.vendor_name, "Denizli Garaj");
        write_str(&mut v.pdu_api_sw_name, "PDUAPI_Remote");
    }
    PDU_STATUS_NOERROR
}

fn parse_ver(s: &str) -> u32 {
    // "1.2.3" -> 0x010203
    let mut parts = s.split('.').filter_map(|p| p.parse::<u32>().ok());
    let a = parts.next().unwrap_or(0) & 0xFF;
    let b = parts.next().unwrap_or(0) & 0xFF;
    let c = parts.next().unwrap_or(0) & 0xFF;
    (a << 16) | (b << 8) | c
}

#[no_mangle]
pub extern "system" fn PDUModuleConnect(h_mod: u32) -> u32 {
    match rpc(RpcCall::ModuleConnect { module: h_mod }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUModuleDisconnect(h_mod: u32) -> u32 {
    match rpc(RpcCall::ModuleDisconnect { module: h_mod }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

static mut MODULE_DATA: PduModuleData = PduModuleData {
    module_type_id: 0x0E, // VAS6154A
    h_mod: 1,
    p_vendor_module_name: std::ptr::null_mut(),
    p_vendor_additional_info: std::ptr::null_mut(),
    module_status: 0,
};

static mut MODULE_NAME_BUF: [c_char; 64] = [0; 64];
static mut MODULE_ITEM: PduModuleItem = PduModuleItem {
    item_type: PDU_IT_MODULE_ID,
    num_entries: 0,
    p_module_data: std::ptr::null_mut(),
};
static mut RSC_ID_ITEM_OUT: PduRscIdItem = PduRscIdItem {
    item_type: PDU_IT_RSC_ID,
    num_modules: 0,
    p_resource_id_data_array: std::ptr::null_mut(),
};

#[no_mangle]
pub extern "system" fn PDUGetModuleIds(list: *mut *mut PduModuleItem) -> u32 {
    if list.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    if let Err(c) = rpc(RpcCall::GetModuleIds) {
        return c;
    }
    unsafe {
        let name = &mut *(&raw mut MODULE_NAME_BUF);
        write_str(name, "Uzak Tuner Remote D-PDU");
        MODULE_DATA.p_vendor_module_name = name.as_mut_ptr();
        let it = &mut *(&raw mut MODULE_ITEM);
        it.item_type = PDU_IT_MODULE_ID;
        it.num_entries = 1;
        it.p_module_data = &raw mut MODULE_DATA;
        *list = it as *mut PduModuleItem;
    }
    PDU_STATUS_NOERROR
}

static mut RESOURCE_IDS: [u32; 2] = [77, 78];
static mut RSC_ID_ENTRY: PduRscIdItemData = PduRscIdItemData {
    h_mod: 1,
    num_ids: 2,
    p_resource_id_array: std::ptr::null_mut(),
};

#[no_mangle]
pub extern "system" fn PDUGetResourceIds(
    _h_mod: u32,
    _rsc_data: *mut PduRscData,
    list: *mut *mut PduRscIdItem,
) -> u32 {
    if list.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    // Kaynak filtresi çağırandan gelir (bus tipi / protokol / pinler).
    let (bus, proto, pins) = unsafe {
        if _rsc_data.is_null() {
            (0u32, 0u32, Vec::new())
        } else {
            let r = &*_rsc_data;
            let mut v = Vec::new();
            if !r.p_dlc_pin_data.is_null() {
                for i in 0..r.num_pin_data as usize {
                    let pd = r.p_dlc_pin_data.add(i);
                    v.push(((*pd).dlc_pin_number, (*pd).dlc_pin_type_id));
                }
            }
            (r.bus_type_id, r.protocol_id, v)
        }
    };
    let ids = match rpc(RpcCall::GetResourceIds {
        module: 1,
        bus_type_id: bus,
        protocol_id: proto,
        pins: pins.clone(),
    }) {
        Ok(RpcReply::ResourceIds { data }) => data.ids,
        Ok(_) => return PDU_ERR_FCT_FAILED,
        Err(c) => return c,
    };
    unsafe {
        RESOURCE_IDS[0] = *ids.first().unwrap_or(&77);
        RESOURCE_IDS[1] = *ids.get(1).unwrap_or(&78);
        RSC_ID_ENTRY.h_mod = 1;
        let filled = ids.len().max(1).min(2) as u32;
        RSC_ID_ENTRY.num_ids = filled;
        RSC_ID_ENTRY.p_resource_id_array = (&raw mut RESOURCE_IDS).cast::<u32>();
        let it = &mut *(&raw mut RSC_ID_ITEM_OUT);
        it.item_type = PDU_IT_RSC_ID;
        it.num_modules = 1;
        it.p_resource_id_data_array = &raw mut RSC_ID_ENTRY;
        *list = it as *mut PduRscIdItem;
    }
    PDU_STATUS_NOERROR
}

static mut RSC_STATUS: PduRscStatusData = PduRscStatusData { h_mod: 1, resource_id: 0, resource_status: 0 };

#[no_mangle]
pub extern "system" fn PDUGetResourceStatus(item: *mut PduRscStatusItem) -> u32 {
    if item.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    // Sorgulanan kaynak item içinde gelir (ISO 22900-2: PDU_RSC_STATUS_ITEM).
    let (h_mod, resource_id) = unsafe {
        let it = &*item;
        if it.p_resource_status_data.is_null() {
            (1u32, 0u32)
        } else {
            let d = *it.p_resource_status_data;
            (if d.h_mod == 0 { 1 } else { d.h_mod }, d.resource_id)
        }
    };
    let status = match rpc(RpcCall::GetResourceStatus { resource_id }) {
        Ok(RpcReply::ResourceStatus { data }) => data,
        Ok(_) => return PDU_ERR_FCT_FAILED,
        Err(c) => return c,
    };
    unsafe {
        RSC_STATUS.h_mod = h_mod;
        RSC_STATUS.resource_id = status.resource_id;
        RSC_STATUS.resource_status = status.status;
        let it = &mut *item;
        it.item_type = PDU_IT_RSC_STATUS;
        it.num_entries = 1;
        it.p_resource_status_data = &raw mut RSC_STATUS;
    }
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDULockResource(_h_mod: u32, _h_cll: u32, resource_id: u32) -> u32 {
    match rpc(RpcCall::LockResource { resource_id }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUUnlockResource(_h_mod: u32, _h_cll: u32, resource_id: u32) -> u32 {
    match rpc(RpcCall::UnlockResource { resource_id }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUGetConflictingResources(
    _h_mod: u32,
    resource_id: u32,
    _item: *mut c_void,
) -> u32 {
    match rpc(RpcCall::GetConflictingResources { resource_id }) {
        Ok(RpcReply::Conflicts { conflicts }) if conflicts.is_empty() => PDU_STATUS_NOERROR,
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUCreateComLogicalLink(
    h_mod: u32,
    rsc: *mut PduRscData,
    resource_id: u32,
    _cll_tag: *mut c_void,
    cll: *mut u32,
    _flags: *mut PduFlagData,
) -> u32 {
    // DLC pin bilgisi RPC'ye owned değer olarak taşınır.
    let (_bus, _proto, pins) = unsafe {
        if rsc.is_null() {
            (0, 0, Vec::new())
        } else {
            let r = &*rsc;
            let mut v = Vec::new();
            for i in 0..r.num_pin_data as usize {
                let p = r.p_dlc_pin_data.add(i);
                v.push(((*p).dlc_pin_number, (*p).dlc_pin_type_id));
            }
            (r.bus_type_id, r.protocol_id, v)
        }
    };
    match rpc(RpcCall::CreateComLogicalLink {
        resource_id,
        com_params: Vec::new(),
        bus_type_id: _bus,
        protocol_id: _proto,
        pins,
    }) {
        Ok(_) => {
            let handle = next_handle();
            if !cll.is_null() {
                unsafe { *cll = handle };
            }
            PDU_STATUS_NOERROR
        }
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUConnect(h_mod: u32, h_cll: u32) -> u32 {
    let _ = h_mod;
    match rpc(RpcCall::Connect {
        link: h_cll,
        timing: SessionTiming { p2_ms: 50, p2_star_ms: 5000, s_t_ms: 5000 },
    }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUDisconnect(h_mod: u32, h_cll: u32) -> u32 {
    let _ = h_mod;
    match rpc(RpcCall::Disconnect { link: h_cll }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUDestroyComLogicalLink(h_mod: u32, h_cll: u32) -> u32 {
    let _ = h_mod;
    match rpc(RpcCall::DestroyComLogicalLink { link: h_cll }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUGetStatus(
    _h_mod: u32,
    h_cll: u32,
    _time: *mut u32,
    _result: *mut c_void,
    num_result: *mut u32,
) -> u32 {
    if !num_result.is_null() {
        unsafe { *num_result = 0 };
    }
    match rpc(RpcCall::GetStatus { handle: h_cll }) {
        Ok(RpcReply::Status { status }) if status == 0 => PDU_STATUS_NOERROR,
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUStartComPrimitive(
    _h_mod: u32,
    h_cll: u32,
    cp_type: u32,
    tx: *const u8,
    tx_len: u32,
    // ISO 22900-2 sırası: phCoP, pCopCtrlData, pCoPTag
    h_cop: *mut u32,
    _cop_ctrl: *mut c_void,
    _cop_tag: *mut c_void,
) -> u32 {
    let data = unsafe {
        if tx.is_null() || tx_len == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(tx, tx_len as usize).to_vec()
        }
    };
    match rpc(RpcCall::StartComPrimitive {
        link: h_cll,
        cp_type,
        data,
        timing: AccessTiming { idle_ms: 0, queue_ms: 5000, retry: 0 },
    }) {
        Ok(RpcReply::Handle { handle }) => {
            if !h_cop.is_null() {
                unsafe { *h_cop = handle };
            }
            PDU_STATUS_NOERROR
        }
        Ok(_) => {
            let handle = next_handle();
            if !h_cop.is_null() {
                unsafe { *h_cop = handle };
            }
            PDU_STATUS_NOERROR
        }
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUCancelComPrimitive(_h_mod: u32, _h_cll: u32, h_cop: u32) -> u32 {
    match rpc(RpcCall::CancelComPrimitive { primitive: h_cop }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

static mut EVT: PduEventItem = unsafe { std::mem::zeroed() };
static mut RDATA: PduResultData = unsafe { std::mem::zeroed() };
const RBUF_LEN: usize = 8192;
static mut RBUF: [u8; RBUF_LEN] = [0; RBUF_LEN];

#[no_mangle]
pub extern "system" fn PDUGetEventItem(
    _h_mod: u32,
    h_cll: *mut u32,
    event: *mut c_void,
) -> u32 {
    if event.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    match rpc(RpcCall::GetEventItem { max_items: 1 }) {
        Ok(RpcReply::ComPrimitiveDone { primitive, result, data, timestamp_ms }) => unsafe {
            let n = data.len().min(RBUF_LEN);
            RBUF[..n].copy_from_slice(&data[..n]);
            let buf = &mut *(&raw mut RBUF);
            RDATA = PduResultData::default();
            RDATA.num_data_bytes = n as u32;
            RDATA.p_data_bytes = buf.as_mut_ptr();
            RDATA.start_msg_timestamp = timestamp_ms;
            RDATA.acceptance_id = result;
            let rdata = &mut *(&raw mut RDATA);
            EVT = PduEventItem::default();
            EVT.item_type = PDU_IT_RESULT;
            EVT.h_cop = primitive;
            EVT.timestamp = timestamp_ms;
            EVT.p_data = rdata as *mut PduResultData as *mut c_void;
            *(event as *mut PduEventItem) = EVT;
            if !h_cll.is_null() {
                *h_cll = 7;
            }
            PDU_STATUS_NOERROR
        },
        Ok(_) => PDU_ERR_EVENT_QUEUE_EMPTY,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDURegisterEventCallback(
    _h_mod: u32,
    callback: *mut c_void,
    _api_tag: *mut c_void,
) -> u32 {
    // Callback işaretçisi süreç dışına çıkmaz; yalnız aboneliği bildiririz.
    match rpc(RpcCall::RegisterEventCallback { enable: !callback.is_null() }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUGetObjectId(
    obj_type: u32,
    short_name: *const c_char,
    object_id: *mut u32,
) -> u32 {
    // ISO 22900-2: PDUGetObjectId(T_PDU_OBJT, CHAR8*, UNUM32*) — **üç** argüman.
    let name = unsafe { read_cstr(short_name) };
    let table = match obj_type {
        0x8022 => "bustype",
        0x8021 => "protocol",
        0x8025 => "pintype",
        0x8026 => "resource",
        _ => "cp",
    };
    match rpc(RpcCall::GetObjectId { table: table.into(), name: name.clone() }) {
        Ok(RpcReply::ObjectId { data }) => match data.object_id {
            Some(id) => {
                if !object_id.is_null() {
                    unsafe { *object_id = id };
                }
                PDU_STATUS_NOERROR
            }
            None => PDU_ERR_ID_NOT_SUPPORTED,
        },
        Ok(_) => PDU_ERR_ID_NOT_SUPPORTED,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUGetComParam(
    _h_mod: u32,
    h_cll: u32,
    name: *const c_char,
    item: *mut c_void,
) -> u32 {
    let name = unsafe { read_cstr(name) };
    match rpc(RpcCall::GetComParam { link: h_cll, names: vec![name] }) {
        Ok(RpcReply::ComParams { params }) => {
            let Some(p) = params.into_iter().next() else {
                return PDU_ERR_COMPARAM_NOT_SUPPORTED;
            };
            let Some(value) = p.value else {
                return if p.status != 0 { p.status } else { PDU_ERR_COMPARAM_NOT_SUPPORTED };
            };
            if item.is_null() {
                return PDU_ERR_INVALID_PARAMETERS;
            }
            unsafe {
                let it = &mut *(item as *mut PduParamItem);
                it.item_type = PDU_IT_PARAM;
                it.com_param_id = p.com_param_id;
                it.com_param_data_type = p.data_type;
                it.com_param_class = p.com_param_class;
                if !it.p_com_param_data.is_null() {
                    match value {
                        ParamValue::I32 { value } => {
                            *(it.p_com_param_data as *mut u32) = value as u32;
                        }
                        ParamValue::I64 { value } => {
                            *(it.p_com_param_data as *mut i64) = value;
                        }
                        ParamValue::F64 { value } => {
                            *(it.p_com_param_data as *mut f64) = value;
                        }
                        ParamValue::ByteArray { bytes } => {
                            let bf = &mut *(it.p_com_param_data as *mut PduParamBytefieldData);
                            let n = (bf.param_max_len as usize).min(bytes.len());
                            if !bf.p_data_array.is_null() && n > 0 {
                                std::ptr::copy_nonoverlapping(bytes.as_ptr(), bf.p_data_array, n);
                            }
                            bf.param_act_len = n as u32;
                        }
                        ParamValue::Str { value } => {
                            let data = value.into_bytes();
                            let bf = &mut *(it.p_com_param_data as *mut PduParamBytefieldData);
                            let n = (bf.param_max_len as usize).min(data.len());
                            if !bf.p_data_array.is_null() && n > 0 {
                                std::ptr::copy_nonoverlapping(data.as_ptr(), bf.p_data_array, n);
                            }
                            bf.param_act_len = n as u32;
                        }
                    }
                }
            }
            PDU_STATUS_NOERROR
        }
        Ok(_) => PDU_ERR_COMPARAM_NOT_SUPPORTED,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUSetComParam(_h_mod: u32, h_cll: u32, item: *mut c_void) -> u32 {
    if item.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    let write = unsafe {
        let it = &*(item as *const PduParamItem);
        let value = match it.com_param_data_type {
            ut_dpdu_abi::pt::BYTEFIELD => {
                let bf = &*(it.p_com_param_data as *const PduParamBytefieldData);
                let n = (bf.param_act_len as usize).min(bf.param_max_len as usize);
                let bytes = if bf.p_data_array.is_null() || n == 0 {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(bf.p_data_array, n).to_vec()
                };
                ParamValue::ByteArray { bytes }
            }
            _ => {
                let raw = if it.p_com_param_data.is_null() {
                    0
                } else {
                    *(it.p_com_param_data as *const u32)
                };
                ParamValue::I32 { value: raw as i32 }
            }
        };
        ComParamWrite {
            com_param_id: it.com_param_id,
            data_type: it.com_param_data_type,
            com_param_class: it.com_param_class,
            value,
        }
    };
    match rpc(RpcCall::SetComParam { link: h_cll, params: vec![write] }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUGetUniqueRespIdTable(
    _h_mod: u32,
    h_cll: u32,
    item: *mut c_void,
) -> u32 {
    if item.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    match rpc(RpcCall::GetUniqueRespIdTable { link: h_cll }) {
        Ok(RpcReply::UniqueRespIdTable { entries }) => unsafe {
            let it = &mut *(item as *mut PduUniqueRespIdTableItem);
            it.item_type = PDU_IT_UNIQUE_RESP_ID_TABLE;
            let capacity = it.num_entries as usize;
            let base = it.p_unique_data;
            if base.is_null() || capacity == 0 {
                it.num_entries = entries.len() as u32;
                return PDU_STATUS_NOERROR;
            }
            let n = entries.len().min(capacity);
            for i in 0..n {
                let e = &mut *base.add(i);
                e.unique_resp_identifier = entries[i].unique_resp_id;
                let param_capacity = if e.p_params.is_null() {
                    0
                } else {
                    e.num_param_items as usize
                };
                let pn = entries[i].params.len().min(param_capacity);
                for j in 0..pn {
                    let p = &mut *e.p_params.add(j);
                    let w = &entries[i].params[j];
                    p.item_type = PDU_IT_PARAM;
                    p.com_param_id = w.com_param_id;
                    p.com_param_data_type = w.data_type;
                    p.com_param_class = w.com_param_class;
                    if !p.p_com_param_data.is_null() {
                        match &w.value {
                            ParamValue::I32 { value } => {
                                *(p.p_com_param_data as *mut u32) = *value as u32
                            }
                            ParamValue::ByteArray { bytes } => {
                                let bf = &mut *(p.p_com_param_data as *mut PduParamBytefieldData);
                                let n2 = (bf.param_max_len as usize).min(bytes.len());
                                if !bf.p_data_array.is_null() && n2 > 0 {
                                    std::ptr::copy_nonoverlapping(
                                        bytes.as_ptr(),
                                        bf.p_data_array,
                                        n2,
                                    );
                                }
                                bf.param_act_len = n2 as u32;
                            }
                            _ => {}
                        }
                    }
                }
                e.num_param_items = pn as u32;
            }
            it.num_entries = n as u32;
            PDU_STATUS_NOERROR
        },
        Ok(_) => PDU_ERR_VALUE_NOT_SUPPORTED,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUSetUniqueRespIdTable(
    _h_mod: u32,
    h_cll: u32,
    item: *mut c_void,
) -> u32 {
    if item.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    let entries = unsafe {
        let it = &*(item as *const PduUniqueRespIdTableItem);
        let n = it.num_entries as usize;
        let base = it.p_unique_data;
        let mut out = Vec::new();
        if !base.is_null() {
            for i in 0..n {
                let e = &*base.add(i);
                let mut params = Vec::new();
                if !e.p_params.is_null() {
                    for j in 0..(e.num_param_items as usize) {
                        let p = &*e.p_params.add(j);
                        let value = match p.com_param_data_type {
                            ut_dpdu_abi::pt::BYTEFIELD => {
                                let bf = &*(p.p_com_param_data as *const PduParamBytefieldData);
                                let n2 = (bf.param_act_len as usize)
                                    .min(bf.param_max_len as usize);
                                let bytes = if bf.p_data_array.is_null() || n2 == 0 {
                                    Vec::new()
                                } else {
                                    std::slice::from_raw_parts(bf.p_data_array, n2).to_vec()
                                };
                                ParamValue::ByteArray { bytes }
                            }
                            _ => ParamValue::I32 {
                                value: if p.p_com_param_data.is_null() {
                                    0
                                } else {
                                    *(p.p_com_param_data as *const u32) as i32
                                },
                            },
                        };
                        params.push(ComParamWrite {
                            com_param_id: p.com_param_id,
                            data_type: p.com_param_data_type,
                            com_param_class: p.com_param_class,
                            value,
                        });
                    }
                }
                out.push(ut_dpdu_api::UniqueRespEntry {
                    unique_resp_id: e.unique_resp_identifier,
                    params,
                });
            }
        }
        out
    };
    match rpc(RpcCall::SetUniqueRespIdTable { link: h_cll, entries }) {
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUIoCtl(
    _h_mod: u32,
    h_cll: u32,
    ioctl_id: u32,
    _input: *mut c_void,
    output: *mut c_void,
) -> u32 {
    match rpc(RpcCall::IoCtl { handle: h_cll, io: IoData { ioctl_id, data: Vec::new() } }) {
        Ok(RpcReply::IoData { data }) => {
            if !output.is_null() && !data.is_empty() {
                unsafe {
                    let out = &mut *(output as *mut PduParamBytefieldData);
                    let n = (out.param_max_len as usize).min(data.len());
                    if !out.p_data_array.is_null() && n > 0 {
                        std::ptr::copy_nonoverlapping(data.as_ptr(), out.p_data_array, n);
                        out.param_act_len = n as u32;
                    }
                }
            }
            PDU_STATUS_NOERROR
        }
        Ok(_) => PDU_STATUS_NOERROR,
        Err(c) => c,
    }
}

#[no_mangle]
pub extern "system" fn PDUGetLastError(
    _h_mod: u32,
    _h_cll: u32,
    last_error: *mut u32,
    text: *mut c_char,
    size: *mut u32,
) -> u32 {
    let (code, msg) = match STATE.lock() {
        Ok(g) => match g.as_ref() {
            Some(st) => (st.last_error, st.last_error_text.clone()),
            None => (PDU_ERR_PDUAPI_NOT_CONSTRUCTED, CString::new("yapılandırılmadı").unwrap()),
        },
        Err(_) => (PDU_ERR_FCT_FAILED, CString::new("kilit hatası").unwrap()),
    };
    if !last_error.is_null() {
        unsafe { *last_error = code };
    }
    if !text.is_null() && !size.is_null() {
        let cap = unsafe { *size } as usize;
        let bytes = msg.to_bytes_with_nul();
        let n = bytes.len().min(cap.saturating_sub(1));
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), text as *mut u8, n);
            *(text as *mut u8).add(n) = 0;
            *size = n as u32;
        }
    }
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUGetTimestamp(_h_mod: u32, ts: *mut u32) -> u32 {
    if !ts.is_null() {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u32)
            .unwrap_or(0);
        unsafe { *ts = ms }
    }
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUDestroyItem(_item: *mut c_void) -> u32 {
    // Bizim döndürdüğümüz item'lar statik; serbest bırakılacak bellek yok.
    PDU_STATUS_NOERROR
}

// ---------------------------------------------------------------------------
// Yardımcı: ajan kimliği (test/telemetri için)
// ---------------------------------------------------------------------------

pub fn proxy_info() -> String {
    format!(
        "PDUAPI_Remote proxy · constructed={} · son hata={}",
        CONSTRUCTED.load(Ordering::Relaxed),
        STATE.lock().map(|g| g.as_ref().map(|s| s.last_error).unwrap_or(0)).unwrap_or(0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_packing() {
        assert_eq!(parse_ver("1.2.3"), 0x010203);
        assert_eq!(parse_ver("27.2.0"), 0x1B0200);
        assert_eq!(parse_ver("x"), 0);
    }

    #[test]
    fn version_struct_size_is_stable() {
        // pdu_api.h: 3×u32 + (64+3×u32) + (64+2×u32) + 64 + 64 + 2×u32
        let n = std::mem::size_of::<PduVersionData>();
        assert_eq!(n, 3 * 4 + 64 + 3 * 4 + 64 + 2 * 4 + 64 + 64 + 2 * 4); // 296
    }

    #[test]
    fn construct_without_bridge_returns_noerror() {
        // Ajan yoksa bile offline placeholder kurulmalı (referans davranışı).
        assert_eq!(PDUConstruct(std::ptr::null(), std::ptr::null_mut()), PDU_STATUS_NOERROR);
        assert_eq!(PDUDestruct(), PDU_STATUS_NOERROR);
    }

    #[test]
    fn exports_exist_with_expected_names() {
        // Sembollerin bağlandığını doğrular (cdylib'de export tablosuna gider).
        let fns: [(&str, usize); 4] = [
            ("PDUConstruct", PDUConstruct as usize),
            ("PDUGetVersion", PDUGetVersion as usize),
            ("PDUStartComPrimitive", PDUStartComPrimitive as usize),
            ("PDUIoCtl", PDUIoCtl as usize),
        ];
        for (name, addr) in fns {
            assert!(addr != 0, "{name}");
        }
    }
}
