//! Sahte J2534 PassThru DLL'i — donanımsız J2534 zinciri testi.
//!
//! ISO15765 kanalı açar; yazılan UDS isteğine (ISO-TP tek kare) yanıt üretir ve
//! `PassThruReadMsgs` ile verir. `22 F1 90` → `62 F1 90` + VIN.

use std::collections::VecDeque;
use std::ffi::c_char;
use std::sync::Mutex;
use ut_dpdu_api::j2534::{err, proto, DATA_LEN};

#[repr(C)]
pub struct PassThruMsgRaw {
    pub protocol_id: u32,
    pub rx_status: u32,
    pub tx_flags: u32,
    pub timestamp: u32,
    pub data_size: u32,
    pub extra_data_index: u32,
    pub data: [u8; DATA_LEN],
}

static RX: Mutex<VecDeque<Vec<u8>>> = Mutex::new(VecDeque::new());
static LAST_ERROR: Mutex<Option<Vec<u8>>> = Mutex::new(None);

fn set_err(text: &str) {
    let mut v = text.as_bytes().to_vec();
    v.push(0);
    *LAST_ERROR.lock().unwrap() = Some(v);
}

#[no_mangle]
pub extern "system" fn PassThruOpen(_name: *mut std::ffi::c_void, id: *mut u32) -> i32 {
    if !id.is_null() {
        unsafe { *id = 1 };
    }
    0
}

#[no_mangle]
pub extern "system" fn PassThruClose(_id: u32) -> i32 {
    0
}

#[no_mangle]
pub extern "system" fn PassThruConnect(
    _dev: u32,
    protocol: u32,
    _flags: u32,
    _baud: u32,
    ch: *mut u32,
) -> i32 {
    if protocol != proto::ISO15765 && protocol != proto::CAN {
        set_err("desteklenmeyen protokol");
        return err::ERR_INVALID_PROTOCOL_ID as i32;
    }
    if !ch.is_null() {
        unsafe { *ch = 1 };
    }
    0
}

#[no_mangle]
pub extern "system" fn PassThruDisconnect(_ch: u32) -> i32 {
    0
}

#[no_mangle]
pub extern "system" fn PassThruWriteMsgs(
    _ch: u32,
    msgs: *mut PassThruMsgRaw,
    count: *mut u32,
    _timeout: u32,
) -> i32 {
    if msgs.is_null() || count.is_null() {
        return err::ERR_NULL_PARAMETER as i32;
    }
    let m = unsafe { &*msgs };
    let n = (m.data_size as usize).min(DATA_LEN);
    let data = &m.data[..n];
    // ISO-TP tek kare: PCI 0x0N + UDS
    let uds: Vec<u8> = if n > 0 && data[0] <= 0x07 { data[1..].to_vec() } else { data.to_vec() };
    let resp_uds: Vec<u8> = if uds == [0x22, 0xF1, 0x90] {
        let mut v = vec![0x62, 0xF1, 0x90];
        v.extend_from_slice(b"WVWZZZ1JZX000001");
        v
    } else if uds.first() == Some(&0x10) || uds.first() == Some(&0x3E) {
        vec![uds[0] + 0x40, 0x00]
    } else {
        vec![0x7F, *uds.first().unwrap_or(&0), 0x11]
    };
    // ISO-TP tek kare olarak paketle
    let mut frame = vec![resp_uds.len() as u8];
    frame.extend_from_slice(&resp_uds);
    RX.lock().unwrap().push_back(frame);
    unsafe { *count = 1 };
    0
}

#[no_mangle]
pub extern "system" fn PassThruReadMsgs(
    _ch: u32,
    msgs: *mut PassThruMsgRaw,
    count: *mut u32,
    _timeout: u32,
) -> i32 {
    if msgs.is_null() || count.is_null() {
        return err::ERR_NULL_PARAMETER as i32;
    }
    let next = RX.lock().unwrap().pop_front();
    let Some(data) = next else {
        unsafe { *count = 0 };
        return err::ERR_BUFFER_EMPTY as i32;
    };
    unsafe {
        let m = &mut *msgs;
        let n = data.len().min(DATA_LEN);
        m.protocol_id = proto::ISO15765;
        m.rx_status = 0;
        m.tx_flags = 0;
        m.timestamp = 1;
        m.extra_data_index = 0;
        m.data[..n].copy_from_slice(&data[..n]);
        m.data_size = n as u32;
        *count = 1;
    }
    0
}

#[no_mangle]
pub extern "system" fn PassThruStartMsgFilter(
    _ch: u32,
    _filter_type: u32,
    _mask: *mut PassThruMsgRaw,
    _pattern: *mut PassThruMsgRaw,
    _flow: *mut PassThruMsgRaw,
    filter_id: *mut u32,
) -> i32 {
    if !filter_id.is_null() {
        unsafe { *filter_id = 1 };
    }
    0
}

#[no_mangle]
pub extern "system" fn PassThruStopMsgFilter(_ch: u32, _id: u32) -> i32 {
    0
}

#[no_mangle]
pub extern "system" fn PassThruStartPeriodicMsg(
    _ch: u32,
    _msg: *mut PassThruMsgRaw,
    msg_id: *mut u32,
    _interval: u32,
) -> i32 {
    if !msg_id.is_null() {
        unsafe { *msg_id = 1 };
    }
    0
}

#[no_mangle]
pub extern "system" fn PassThruStopPeriodicMsg(_ch: u32, _id: u32) -> i32 {
    0
}

#[no_mangle]
pub extern "system" fn PassThruSetProgrammingVoltage(_dev: u32, _pin: u32, _mv: u32) -> i32 {
    0
}

#[no_mangle]
pub extern "system" fn PassThruReadVersion(
    _dev: u32,
    fw: *mut c_char,
    dll: *mut c_char,
    api: *mut c_char,
) -> i32 {
    let put = |dst: *mut c_char, s: &str| {
        if dst.is_null() {
            return;
        }
        let b = s.as_bytes();
        unsafe {
            std::ptr::copy_nonoverlapping(b.as_ptr(), dst as *mut u8, b.len());
            *(dst as *mut u8).add(b.len()) = 0;
        }
    };
    put(fw, "FAKE-FW-1.0");
    put(dll, if cfg!(target_pointer_width = "64") { "FAKE-PT-x64" } else { "FAKE-PT-x86" });
    put(api, "04.04");
    0
}

#[no_mangle]
pub extern "system" fn PassThruGetLastError(desc: *mut c_char) -> i32 {
    if desc.is_null() {
        return err::ERR_NULL_PARAMETER as i32;
    }
    let msg = LAST_ERROR.lock().unwrap().clone().unwrap_or_else(|| b"hata yok\0".to_vec());
    unsafe {
        std::ptr::copy_nonoverlapping(msg.as_ptr(), desc as *mut u8, msg.len());
    }
    0
}

#[no_mangle]
pub extern "system" fn PassThruIoctl(
    _ch: u32,
    ioctl_id: u32,
    _input: *mut std::ffi::c_void,
    output: *mut std::ffi::c_void,
) -> i32 {
    if ioctl_id == ut_dpdu_api::j2534::ioctl::READ_VBATT && !output.is_null() {
        // J2534: READ_VBATT çıkışı 4 baytlık unsigned long (mV)
        unsafe { *(output as *mut u32) = 12_450 };
    }
    0
}
