//! `PassThru_Remote_x64.dll` — J2534 PassThru 04.04 proxy'si (15 export).
//!
//! ODIS/VCTool/Xentry gibi uygulamalar bu DLL'i yerel bir PassThru sürücüsü sanır.
//! Çağrılar `UTJ1` zarfına çevrilip `127.0.0.1:27900` üzerinden operator → TLS tüneli →
//! ajan → gerçek vendor PassThru DLL'ine gider. `PASSTHRU_MSG` içindeki 4128 baytlık `Data`
//! dizisi owned değere kopyalanır; ağdan işaretçi geçmez.

use std::ffi::{c_char, c_void, CStr};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use ut_dpdu_api::j2534::{self, err, J2534Call, J2534Envelope, J2534Reply, J2534ReplyEnvelope};
use ut_dpdu_api::local;

pub const DATA_LEN: usize = j2534::DATA_LEN;

/// J2534 `PASSTHRU_MSG` (04.04) — `Data[4128]`.
#[repr(C)]
pub struct PassThruMsg {
    pub protocol_id: u32,
    pub rx_status: u32,
    pub tx_flags: u32,
    pub timestamp: u32,
    pub data_size: u32,
    pub extra_data_index: u32,
    pub data: [u8; DATA_LEN],
}

impl Default for PassThruMsg {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

struct State {
    stream: Option<std::net::TcpStream>,
    last_error: String,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

fn next_id() -> u32 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

fn set_last_error(msg: impl Into<String>) -> i32 {
    if let Ok(mut g) = STATE.lock() {
        if let Some(st) = g.as_mut() {
            st.last_error = msg.into();
        }
    }
    err::ERR_FAILED as i32
}

/// Yerel RPC: tek istek/yanıt.
fn rpc(call: J2534Call) -> Result<J2534Reply, u32> {
    let mut guard = STATE.lock().map_err(|_| err::ERR_FAILED)?;
    let st = guard.as_mut().ok_or(err::ERR_FAILED)?;
    if st.stream.is_none() {
        let s = std::net::TcpStream::connect(local::DEFAULT_LOCAL_ADDR)
            .map_err(|_| err::ERR_DEVICE_NOT_CONNECTED)?;
        s.set_nodelay(true).ok();
        let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(60)));
        st.stream = Some(s);
    }
    let stream = st.stream.as_mut().expect("stream");
    let request_id = next_id() as u64;
    let env = J2534Envelope { session_id: 1, request_id, payload: call };
    let body = j2534::encode(&env).map_err(|_| err::ERR_FAILED)?;
    local::write_raw(stream, &body).map_err(|_| err::ERR_DEVICE_NOT_CONNECTED)?;
    let raw = local::read_raw(stream).map_err(|_| err::ERR_DEVICE_NOT_CONNECTED)?;
    let reply = j2534::decode_reply(&raw).map_err(|_| err::ERR_FAILED)?;
    match reply.payload {
        J2534Reply::Error { code, message } => {
            st.last_error = message;
            Err(code)
        }
        other => Ok(other),
    }
}

unsafe fn msg_in(p: *mut PassThruMsg) -> j2534::Msg {
    if p.is_null() {
        return j2534::Msg::default();
    }
    let m = &*p;
    let n = (m.data_size as usize).min(DATA_LEN);
    j2534::Msg {
        protocol_id: m.protocol_id,
        rx_status: m.rx_status,
        tx_flags: m.tx_flags,
        timestamp: m.timestamp,
        extra_data_index: m.extra_data_index,
        data: m.data[..n].to_vec(),
    }
}

unsafe fn msg_out(p: *mut PassThruMsg, m: &j2534::Msg) {
    if p.is_null() {
        return;
    }
    let dst = &mut *p;
    dst.protocol_id = m.protocol_id;
    dst.rx_status = m.rx_status;
    dst.tx_flags = m.tx_flags;
    dst.timestamp = m.timestamp;
    dst.extra_data_index = m.extra_data_index;
    let n = m.data.len().min(DATA_LEN);
    dst.data[..n].copy_from_slice(&m.data[..n]);
    dst.data_size = n as u32;
}

unsafe fn write_cstr(dst: *mut c_char, size: usize, src: &str) {
    if dst.is_null() || size == 0 {
        return;
    }
    let bytes = src.as_bytes();
    let n = bytes.len().min(size - 1);
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst as *mut u8, n);
    *(dst as *mut u8).add(n) = 0;
}

// ---------------------------------------------------------------------------
// 15 export
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "system" fn PassThruOpen(name: *mut c_void, device_id: *mut u32) -> i32 {
    let name = unsafe {
        if name.is_null() {
            String::new()
        } else {
            CStr::from_ptr(name as *const c_char).to_string_lossy().into_owned()
        }
    };
    if let Ok(mut g) = STATE.lock() {
        if g.is_none() {
            *g = Some(State { stream: None, last_error: String::new() });
        }
    }
    match rpc(J2534Call::Open { name }) {
        Ok(_) => {
            let id = next_id();
            if !device_id.is_null() {
                unsafe { *device_id = id };
            }
            0
        }
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruClose(device_id: u32) -> i32 {
    match rpc(J2534Call::Close { device_id }) {
        Ok(_) => 0,
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruConnect(
    device_id: u32,
    protocol_id: u32,
    flags: u32,
    baud_rate: u32,
    channel_id: *mut u32,
) -> i32 {
    match rpc(J2534Call::Connect { device_id, protocol_id, flags, baud_rate }) {
        Ok(J2534Reply::ChannelId { channel_id: ch }) => {
            if !channel_id.is_null() {
                unsafe { *channel_id = ch };
            }
            0
        }
        Ok(_) => {
            if !channel_id.is_null() {
                unsafe { *channel_id = next_id() };
            }
            0
        }
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruDisconnect(channel_id: u32) -> i32 {
    match rpc(J2534Call::Disconnect { channel_id }) {
        Ok(_) => 0,
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruReadMsgs(
    channel_id: u32,
    msgs: *mut PassThruMsg,
    num_msgs: *mut u32,
    timeout: u32,
) -> i32 {
    if msgs.is_null() || num_msgs.is_null() {
        return err::ERR_NULL_PARAMETER as i32;
    }
    let capacity = unsafe { *num_msgs };
    match rpc(J2534Call::ReadMsgs { channel_id, max_msgs: capacity, timeout_ms: timeout }) {
        Ok(J2534Reply::Msgs { msgs: list }) => {
            let n = list.len().min(capacity as usize);
            for (i, m) in list.iter().take(n).enumerate() {
                unsafe { msg_out(msgs.add(i), m) };
            }
            unsafe { *num_msgs = n as u32 };
            if n == 0 {
                err::ERR_BUFFER_EMPTY as i32
            } else {
                0
            }
        }
        Ok(_) => {
            unsafe { *num_msgs = 0 };
            err::ERR_BUFFER_EMPTY as i32
        }
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruWriteMsgs(
    channel_id: u32,
    msgs: *mut PassThruMsg,
    num_msgs: *mut u32,
    timeout: u32,
) -> i32 {
    if msgs.is_null() || num_msgs.is_null() {
        return err::ERR_NULL_PARAMETER as i32;
    }
    let count = unsafe { *num_msgs };
    if count == 0 {
        return err::ERR_NULL_PARAMETER as i32;
    }
    let msg = unsafe { msg_in(msgs) };
    match rpc(J2534Call::WriteMsgs { channel_id, msg, timeout_ms: timeout }) {
        Ok(_) => {
            unsafe { *num_msgs = 1 };
            0
        }
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruStartMsgFilter(
    channel_id: u32,
    filter_type: u32,
    mask: *mut PassThruMsg,
    pattern: *mut PassThruMsg,
    flow_control: *mut PassThruMsg,
    filter_id: *mut u32,
) -> i32 {
    let (mask, pattern, flow) = unsafe { (msg_in(mask), msg_in(pattern), msg_in(flow_control)) };
    match rpc(J2534Call::StartMsgFilter {
        channel_id,
        filter_type,
        mask,
        pattern,
        flow_control: flow,
    }) {
        Ok(J2534Reply::FilterId { filter_id: id }) => {
            if !filter_id.is_null() {
                unsafe { *filter_id = id };
            }
            0
        }
        Ok(_) => {
            if !filter_id.is_null() {
                unsafe { *filter_id = next_id() };
            }
            0
        }
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruStopMsgFilter(channel_id: u32, filter_id: u32) -> i32 {
    match rpc(J2534Call::StopMsgFilter { channel_id, filter_id }) {
        Ok(_) => 0,
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruStartPeriodicMsg(
    channel_id: u32,
    msg: *mut PassThruMsg,
    msg_id: *mut u32,
    interval: u32,
) -> i32 {
    let m = unsafe { msg_in(msg) };
    match rpc(J2534Call::StartPeriodicMsg { channel_id, msg: m, interval_ms: interval }) {
        Ok(J2534Reply::MsgId { msg_id: id }) => {
            if !msg_id.is_null() {
                unsafe { *msg_id = id };
            }
            0
        }
        Ok(_) => {
            if !msg_id.is_null() {
                unsafe { *msg_id = next_id() };
            }
            0
        }
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruStopPeriodicMsg(channel_id: u32, msg_id: u32) -> i32 {
    match rpc(J2534Call::StopPeriodicMsg { channel_id, msg_id }) {
        Ok(_) => 0,
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruSetProgrammingVoltage(
    device_id: u32,
    pin: u32,
    voltage: u32,
) -> i32 {
    match rpc(J2534Call::SetProgrammingVoltage { device_id, pin, voltage_mv: voltage }) {
        Ok(_) => 0,
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruReadVersion(
    device_id: u32,
    firmware: *mut c_char,
    dll: *mut c_char,
    api: *mut c_char,
) -> i32 {
    match rpc(J2534Call::ReadVersion { device_id }) {
        Ok(J2534Reply::Version { firmware: fw, dll: dv, api: av }) => {
            unsafe {
                write_cstr(firmware, 80, &fw);
                write_cstr(dll, 80, &dv);
                write_cstr(api, 80, &av);
            }
            0
        }
        Ok(_) => 0,
        Err(code) => code as i32,
    }
}

#[no_mangle]
pub extern "system" fn PassThruGetLastError(description: *mut c_char) -> i32 {
    if description.is_null() {
        return err::ERR_NULL_PARAMETER as i32;
    }
    let msg = match STATE.lock() {
        Ok(g) => g.as_ref().map(|s| s.last_error.clone()).unwrap_or_default(),
        Err(_) => "kilit hatası".to_string(),
    };
    unsafe { write_cstr(description, 256, &msg) };
    0
}

#[no_mangle]
pub extern "system" fn PassThruIoctl(
    channel_id: u32,
    ioctl_id: u32,
    input: *mut c_void,
    output: *mut c_void,
) -> i32 {
    let input_bytes = unsafe {
        if input.is_null() {
            Vec::new()
        } else {
            // SET_CONFIG gibi çağrılarda yapı boyutu bilinmiyor; 64 bayt kopyalanır.
            std::slice::from_raw_parts(input as *const u8, 64).to_vec()
        }
    };
    match rpc(J2534Call::Ioctl { channel_id, ioctl_id, input: input_bytes }) {
        Ok(J2534Reply::IoctlData { data }) => {
            if !output.is_null() && !data.is_empty() {
                unsafe {
                    std::ptr::copy_nonoverlapping(data.as_ptr(), output as *mut u8, data.len().min(64))
                };
            }
            0
        }
        Ok(_) => 0,
        Err(code) => code as i32,
    }
}

pub fn proxy_info() -> String {
    format!("PassThru_Remote · son hata: {}", match STATE.lock() {
        Ok(g) => g.as_ref().map(|s| s.last_error.clone()).unwrap_or_default(),
        Err(_) => "?".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_layout_matches_j2534() {
        // 6 × u32 + 4128 bayt = 24 + 4128
        assert_eq!(std::mem::size_of::<PassThruMsg>(), 24 + DATA_LEN);
    }

    #[test]
    fn msg_roundtrip_through_ffi_buffers() {
        let mut src = PassThruMsg::default();
        src.protocol_id = 6;
        src.data_size = 4;
        src.data[..4].copy_from_slice(&[0x02, 0x22, 0xF1, 0x90]);
        let owned = unsafe { msg_in(&mut src) };
        assert_eq!(owned.data.len(), 4);

        let mut dst = PassThruMsg::default();
        unsafe { msg_out(&mut dst, &owned) };
        assert_eq!(dst.data_size, 4);
        assert_eq!(&dst.data[..4], &[0x02, 0x22, 0xF1, 0x90]);
    }

    #[test]
    fn null_buffers_are_rejected() {
        let mut n = 1u32;
        assert_eq!(
            PassThruReadMsgs(1, std::ptr::null_mut(), &mut n, 10),
            err::ERR_NULL_PARAMETER as i32
        );
    }
}
