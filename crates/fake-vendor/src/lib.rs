//! Sahte vendor D-PDU DLL'i — donanım olmadan ajan/proxy zincirini doğrulamak için.
//!
//! Gerçek bir D-PDU runtime'ın davranışını taklit eder: VAS6154A modül tipi (`0x0E`),
//! HS/LS-CAN resource ID'leri (77/78), sürüm bilgisi.

use std::collections::VecDeque;
use std::ffi::{c_char, c_void};
use std::sync::Mutex;
use ut_dpdu_abi::*;

/// Bekleyen UDS yanıtları (basit olay kuyruğu).
static EVENTS: Mutex<VecDeque<Vec<u8>>> = Mutex::new(VecDeque::new());
const RESULT_BUF_LEN: usize = 512;
static mut RESULT_BUF: [u8; RESULT_BUF_LEN] = [0; RESULT_BUF_LEN];
static mut RESULT: PduResultData = unsafe { std::mem::zeroed() };
static mut EVENT: PduEventItem = unsafe { std::mem::zeroed() };

fn write_buf(dst: &mut [c_char; 64], text: &str) {
    let bytes = text.as_bytes();
    let n = bytes.len().min(dst.len() - 1);
    for i in 0..n {
        dst[i] = bytes[i] as c_char;
    }
    dst[n] = 0;
}

static MODULE_NAME: &[u8] = b"FAKE VAS6154A (simulasyon)\0";
static mut RESOURCE_IDS: [u32; 2] = [77, 78];

#[no_mangle]
pub extern "system" fn PDUConstruct(_option: *const c_char, _tag: *mut c_void) -> u32 {
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUDestruct() -> u32 {
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUGetVersion(_h_mod: u32, version: *mut PduVersionData) -> u32 {
    if version.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    unsafe {
        let v = &mut *version;
        v.mvci_part1_standard_version = 0x0202_0000;
        v.mvci_part2_standard_version = 0x0202_0000;
        v.hw_serial_number = 0x1234_5678;
        write_buf(&mut v.hw_name, "VAS5054A (fake)");
        write_buf(&mut v.fw_name, "1.0.0-fake");
        write_buf(&mut v.vendor_name, "Uzak Tuner Test");
        write_buf(&mut v.pdu_api_sw_name, "fake_pduapi");
    }
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUModuleConnect(_h: u32) -> u32 {
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUModuleDisconnect(_h: u32) -> u32 {
    PDU_STATUS_NOERROR
}

static mut MODULE_ITEM: PduModuleItem = PduModuleItem {
    item_type: PDU_IT_MODULE_ID,
    num_entries: 0,
    p_module_data: std::ptr::null_mut(),
};
static mut RSC_ITEM_OUT: PduRscIdItem = PduRscIdItem {
    item_type: PDU_IT_RSC_ID,
    num_modules: 0,
    p_resource_id_data_array: std::ptr::null_mut(),
};
static mut MODULE_DATA: PduModuleData = PduModuleData {
    module_type_id: 0x0E, // VAS6154A
    h_mod: 1,
    p_vendor_module_name: std::ptr::null_mut(),
    p_vendor_additional_info: std::ptr::null_mut(),
    module_status: 0,
};

#[no_mangle]
pub extern "system" fn PDUGetModuleIds(list: *mut *mut PduModuleItem) -> u32 {
    if list.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    unsafe {
        MODULE_DATA.p_vendor_module_name = MODULE_NAME.as_ptr() as *mut c_char;
        let it = &mut *(&raw mut MODULE_ITEM);
        it.item_type = PDU_IT_MODULE_ID;
        it.num_entries = 1;
        it.p_module_data = &raw mut MODULE_DATA;
        *list = it as *mut PduModuleItem;
    }
    PDU_STATUS_NOERROR
}

static mut RSC_STATUS: PduRscStatusData = PduRscStatusData {
    h_mod: 1,
    resource_id: 77,
    resource_status: 0,
};
static mut RSC_ENTRY: PduRscIdItemData = PduRscIdItemData {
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
    unsafe {
        RSC_ENTRY.num_ids = 2;
        RSC_ENTRY.p_resource_id_array = (&raw mut RESOURCE_IDS).cast::<u32>();
        let it = &mut *(&raw mut RSC_ITEM_OUT);
        it.item_type = PDU_IT_RSC_ID;
        it.num_modules = 1;
        it.p_resource_id_data_array = &raw mut RSC_ENTRY;
        *list = it as *mut PduRscIdItem;
    }
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUGetResourceStatus(item: *mut PduRscStatusItem) -> u32 {
    if item.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    unsafe {
        let it = &mut *item;
        it.item_type = PDU_IT_RSC_STATUS;
        it.num_entries = 1;
        it.p_resource_status_data = &raw mut RSC_STATUS;
        RSC_STATUS.resource_status = 1; // PDU_RSC_STATUS_AVAILABLE
    }
    PDU_STATUS_NOERROR
}

static LAST_ERROR_TEXT: &[u8] = b"sahte vendor: hata yok\0";

#[no_mangle]
pub extern "system" fn PDUGetLastError(
    _h: u32,
    _cll: u32,
    code: *mut u32,
    text: *mut c_char,
    size: *mut u32,
) -> u32 {
    if !code.is_null() {
        unsafe { *code = 0 };
    }
    if !text.is_null() && !size.is_null() {
        let cap = unsafe { *size } as usize;
        let bytes = LAST_ERROR_TEXT;
        let n = bytes.len().min(cap);
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), text as *mut u8, n);
            *size = n as u32;
        }
    }
    PDU_STATUS_NOERROR
}

// ---------------------------------------------------------------------------
// ComLogicalLink + ComPrimitive (UDS yolu)
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "system" fn PDUCreateComLogicalLink(
    _h: u32,
    _rsc: *mut PduRscData,
    _resource_id: u32,
    _cll_tag: *mut c_void,
    cll: *mut u32,
    _flags: *mut PduFlagData,
) -> u32 {
    if cll.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    unsafe { *cll = 7 };
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUDestroyComLogicalLink(_h: u32, _cll: u32) -> u32 {
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUConnect(_h: u32, _cll: u32) -> u32 {
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUDisconnect(_h: u32, _cll: u32) -> u32 {
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUStartComPrimitive(
    _h: u32,
    _cll: u32,
    _ct: u32,
    tx: *const u8,
    tx_len: u32,
    h_cop: *mut u32,
    _ctrl: *mut PduCopCtrlData,
    _tag: *mut c_void,
) -> u32 {
    if h_cop.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    let req = unsafe {
        if tx.is_null() || tx_len == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(tx, tx_len as usize).to_vec()
        }
    };
    // Basit UDS yanıtlayıcı: 22 F1 90 (VIN oku) → 62 F1 90 + 17 bayt VIN
    let resp: Vec<u8> = if req == [0x22, 0xF1, 0x90] {
        let mut v = vec![0x62, 0xF1, 0x90];
        v.extend_from_slice(b"WVWZZZ1JZX000001");
        v
    } else if req.first() == Some(&0x10) || req.first() == Some(&0x3E) {
        // 10 03 / 3E 00 → pozitif yanıt
        let mut v = vec![req[0] + 0x40];
        if req.len() > 1 {
            v.push(0x00);
        }
        v
    } else {
        // olumsuz yanıt: 7F <sid> 11 (service not supported)
        vec![0x7F, *req.first().unwrap_or(&0), 0x11]
    };
    EVENTS.lock().unwrap().push_back(resp);
    unsafe { *h_cop = 42 };
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUCancelComPrimitive(_h: u32, _cop: u32) -> u32 {
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUGetEventItem(_h: u32, cll: *mut u32, item: *mut PduEventItem) -> u32 {
    if item.is_null() {
        return PDU_ERR_INVALID_PARAMETERS;
    }
    let next = {
        let mut q = EVENTS.lock().unwrap();
        q.pop_front()
    };
    let Some(data) = next else {
        return PDU_ERR_EVENT_QUEUE_EMPTY;
    };
    unsafe {
        let n = data.len().min(RESULT_BUF_LEN);
        RESULT_BUF[..n].copy_from_slice(&data[..n]);
        RESULT.num_data_bytes = n as u32;
        RESULT.p_data_bytes = (&raw mut RESULT_BUF).cast::<u8>();
        RESULT.start_msg_timestamp = 1;
        EVENT.item_type = PDU_IT_RESULT;
        EVENT.h_cop = 42;
        EVENT.p_cop_tag = std::ptr::null_mut();
        EVENT.timestamp = 1;
        EVENT.p_data = &raw mut RESULT as *mut c_void;
        if !cll.is_null() {
            *cll = 7;
        }
        *item = EVENT;
    }
    PDU_STATUS_NOERROR
}

#[no_mangle]
pub extern "system" fn PDUIoCtl(
    _h: u32,
    _cll: u32,
    ioctl_id: u32,
    _input: *mut c_void,
    output: *mut c_void,
) -> u32 {
    // 5/6: VBATT / kontak; 4 baytlık LE değer döner.
    if (ioctl_id == 5 || ioctl_id == 6) && !output.is_null() {
        let out = unsafe { &mut *(output as *mut PduParamBytefieldData) };
        let mv: u32 = 12_450;
        let bytes = mv.to_le_bytes();
        let n = (out.param_max_len.min(4)) as usize;
        if !out.p_data_array.is_null() && n > 0 {
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out.p_data_array, n) };
            out.param_act_len = n as u32;
        }
    }
    PDU_STATUS_NOERROR
}

// ---------------------------------------------------------------------------
// ComParam + UniqueRespIdTable + Conflicts (sahte runtime)
// ---------------------------------------------------------------------------

static CP_PHYS_REQ: Mutex<u32> = Mutex::new(0x7E0);
static CP_RESP_ID: Mutex<u32> = Mutex::new(0x7E8);
static URT_LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[no_mangle]
pub extern "system" fn PDUGetComParam(
    _h_mod: u32,
    _h_cll: u32,
    name: *const c_char,
    item: *mut c_void,
) -> u32 {
    if name.is_null() || item.is_null() {
        return 0x11;
    }
    let name = unsafe { std::ffi::CStr::from_ptr(name) }
        .to_string_lossy()
        .to_string();
    let (id, value) = match name.as_str() {
        "CP_CanPhysReqId" => (0x101, *CP_PHYS_REQ.lock().unwrap()),
        "CP_CanRespUSDTiming" => (0x102, 0x32),
        "CP_CanRespUUDTTiming" => (0x103, 0xC8),
        _ => return 0x61,
    };
    unsafe {
        let it = &mut *(item as *mut PduParamItem);
        it.item_type = PDU_IT_PARAM;
        it.com_param_id = id;
        it.com_param_data_type = 0x105;
        it.com_param_class = 3;
        if !it.p_com_param_data.is_null() {
            *(it.p_com_param_data as *mut u32) = value;
        }
    }
    0
}

#[no_mangle]
pub extern "system" fn PDUSetComParam(_h_mod: u32, _h_cll: u32, item: *mut c_void) -> u32 {
    if item.is_null() {
        return 0x11;
    }
    let it = unsafe { &*(item as *const PduParamItem) };
    let raw = if it.p_com_param_data.is_null() {
        0
    } else {
        unsafe { *(it.p_com_param_data as *const u32) }
    };
    match it.com_param_id {
        0x101 => *CP_PHYS_REQ.lock().unwrap() = raw,
        0x104 => *CP_RESP_ID.lock().unwrap() = raw,
        _ => return 0x61,
    }
    0
}

#[no_mangle]
pub extern "system" fn PDUGetUniqueRespIdTable(
    _h_mod: u32,
    _h_cll: u32,
    item: *mut c_void,
) -> u32 {
    if item.is_null() {
        return 0x11;
    }
    unsafe {
        let it = &mut *(item as *mut PduUniqueRespIdTableItem);
        it.item_type = PDU_IT_UNIQUE_RESP_ID_TABLE;
        if it.p_unique_data.is_null() || it.num_entries == 0 {
            it.num_entries = 1;
            return 0;
        }
        let e = &mut *it.p_unique_data;
        e.unique_resp_identifier = 1;
        if !e.p_params.is_null() && e.num_param_items > 0 {
            let p = &mut *e.p_params;
            p.item_type = PDU_IT_PARAM;
            p.com_param_id = 0x101;
            p.com_param_data_type = 0x105;
            p.com_param_class = 6;
            if !p.p_com_param_data.is_null() {
                *(p.p_com_param_data as *mut u32) = *CP_PHYS_REQ.lock().unwrap();
            }
            e.num_param_items = 1;
        }
        it.num_entries = 1;
    }
    0
}

#[no_mangle]
pub extern "system" fn PDUSetUniqueRespIdTable(
    _h_mod: u32,
    h_cll: u32,
    item: *mut c_void,
) -> u32 {
    if item.is_null() {
        return 0x11;
    }
    unsafe {
        let it = &*(item as *const PduUniqueRespIdTableItem);
        let mut line = format!("cll={h_cll} entries={} ", it.num_entries);
        if !it.p_unique_data.is_null() {
            for i in 0..(it.num_entries as usize).min(4) {
                let e = &*it.p_unique_data.add(i);
                line.push_str(&format!(
                    "[id={} n={}]",
                    e.unique_resp_identifier, e.num_param_items
                ));
            }
        }
        URT_LOG.lock().unwrap().push(line);
    }
    0
}

#[no_mangle]
pub extern "system" fn PDUGetConflictingResources(
    _h_mod: u32,
    _resource_id: u32,
    item: *mut c_void,
) -> u32 {
    if item.is_null() {
        return 0x11;
    }
    unsafe {
        let it = &mut *(item as *mut PduRscConflictItem);
        it.item_type = PDU_IT_RSC_CONFLICT;
        it.num_entries = 0;
    }
    0
}
