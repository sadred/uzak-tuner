//! J2534 PassThru vendor DLL'i yükleme ve çağrı eşlemesi.

use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CStr};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use ut_dpdu_api::j2534::{self, err, J2534Call, J2534Envelope, J2534Reply};

pub const DATA_LEN: usize = j2534::DATA_LEN;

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

impl Default for PassThruMsgRaw {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

type FnOpen = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
type FnOne = unsafe extern "system" fn(u32) -> i32;
type FnConnect = unsafe extern "system" fn(u32, u32, u32, u32, *mut u32) -> i32;
type FnReadMsgs = unsafe extern "system" fn(u32, *mut PassThruMsgRaw, *mut u32, u32) -> i32;
type FnWriteMsgs = unsafe extern "system" fn(u32, *mut PassThruMsgRaw, *mut u32, u32) -> i32;
type FnStartFilter =
    unsafe extern "system" fn(u32, u32, *mut PassThruMsgRaw, *mut PassThruMsgRaw, *mut PassThruMsgRaw, *mut u32) -> i32;
type FnTwoIds = unsafe extern "system" fn(u32, u32) -> i32;
type FnStartPeriodic = unsafe extern "system" fn(u32, *mut PassThruMsgRaw, *mut u32, u32) -> i32;
type FnProgVoltage = unsafe extern "system" fn(u32, u32, u32) -> i32;
type FnReadVersion = unsafe extern "system" fn(u32, *mut c_char, *mut c_char, *mut c_char) -> i32;
type FnGetLastError = unsafe extern "system" fn(*mut c_char) -> i32;
type FnIoctl = unsafe extern "system" fn(u32, u32, *mut c_void, *mut c_void) -> i32;

pub struct PassThruApi {
    lib: libloading::Library,
    pub path: PathBuf,
    last_error: Mutex<String>,
}

unsafe impl Send for PassThruApi {}

impl PassThruApi {
    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let lib = unsafe { libloading::Library::new(&path) }
            .map_err(|e| anyhow::anyhow!("PassThru DLL yüklenemedi ({}): {e}", path.display()))?;
        Ok(Self { lib, path, last_error: Mutex::new(String::new()) })
    }

    fn sym<T: Copy>(&self, name: &[u8]) -> Option<T> {
        unsafe { self.lib.get::<T>(name).ok().map(|s| *s) }
    }

    fn note(&self, code: i32) -> u32 {
        if code == 0 {
            return err::STATUS_NOERROR;
        }
        if let Some(f) = self.sym::<FnGetLastError>(b"PassThruGetLastError\0") {
            let mut buf = [0 as c_char; 256];
            unsafe { f(buf.as_mut_ptr()) };
            let msg = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned();
            if let Ok(mut g) = self.last_error.lock() {
                *g = msg;
            }
        }
        code as u32
    }

    pub fn last_error(&self) -> String {
        self.last_error.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn open(&self) -> u32 {
        match self.sym::<FnOpen>(b"PassThruOpen\0") {
            Some(f) => {
                let mut id = 0u32;
                let rc = unsafe { f(std::ptr::null_mut(), &mut id) };
                self.note(rc)
            }
            None => err::ERR_NOT_SUPPORTED_ID,
        }
    }

    pub fn close(&self, device_id: u32) -> u32 {
        match self.sym::<FnOne>(b"PassThruClose\0") {
            Some(f) => self.note(unsafe { f(device_id) }),
            None => err::ERR_NOT_SUPPORTED_ID,
        }
    }

    pub fn connect(&self, device_id: u32, protocol_id: u32, flags: u32, baud: u32) -> (u32, u32) {
        match self.sym::<FnConnect>(b"PassThruConnect\0") {
            Some(f) => {
                let mut ch = 0u32;
                let rc = unsafe { f(device_id, protocol_id, flags, baud, &mut ch) };
                (self.note(rc), ch)
            }
            None => (err::ERR_NOT_SUPPORTED_ID, 0),
        }
    }

    pub fn disconnect(&self, channel_id: u32) -> u32 {
        match self.sym::<FnOne>(b"PassThruDisconnect\0") {
            Some(f) => self.note(unsafe { f(channel_id) }),
            None => err::ERR_NOT_SUPPORTED_ID,
        }
    }

    pub fn write_msg(&self, channel_id: u32, msg: &j2534::Msg, timeout: u32) -> u32 {
        let Some(f) = self.sym::<FnWriteMsgs>(b"PassThruWriteMsgs\0") else {
            return err::ERR_NOT_SUPPORTED_ID;
        };
        let mut raw = PassThruMsgRaw::default();
        raw.protocol_id = msg.protocol_id;
        raw.tx_flags = msg.tx_flags;
        let n = msg.data.len().min(DATA_LEN);
        raw.data[..n].copy_from_slice(&msg.data[..n]);
        raw.data_size = n as u32;
        let mut count = 1u32;
        let rc = unsafe { f(channel_id, &mut raw, &mut count, timeout) };
        self.note(rc)
    }

    pub fn read_msgs(&self, channel_id: u32, max: u32, timeout: u32) -> Vec<j2534::Msg> {
        let Some(f) = self.sym::<FnReadMsgs>(b"PassThruReadMsgs\0") else {
            return Vec::new();
        };
        let cap = max.clamp(1, 8) as usize;
        let mut buf: Vec<PassThruMsgRaw> = (0..cap).map(|_| PassThruMsgRaw::default()).collect();
        let mut count = cap as u32;
        let rc = unsafe { f(channel_id, buf.as_mut_ptr(), &mut count, timeout) };
        if rc != 0 {
            self.note(rc);
            return Vec::new();
        }
        buf.iter()
            .take(count as usize)
            .map(|m| {
                let n = (m.data_size as usize).min(DATA_LEN);
                j2534::Msg {
                    protocol_id: m.protocol_id,
                    rx_status: m.rx_status,
                    tx_flags: m.tx_flags,
                    timestamp: m.timestamp,
                    extra_data_index: m.extra_data_index,
                    data: m.data[..n].to_vec(),
                }
            })
            .collect()
    }

    pub fn start_filter(
        &self,
        channel_id: u32,
        filter_type: u32,
        mask: &j2534::Msg,
        pattern: &j2534::Msg,
        flow: &j2534::Msg,
    ) -> (u32, u32) {
        let Some(f) = self.sym::<FnStartFilter>(b"PassThruStartMsgFilter\0") else {
            return (err::ERR_NOT_SUPPORTED_ID, 0);
        };
        let mut m = PassThruMsgRaw::default();
        let mut p = PassThruMsgRaw::default();
        let mut fc = PassThruMsgRaw::default();
        for (raw, msg) in [(&mut m, mask), (&mut p, pattern), (&mut fc, flow)] {
            raw.protocol_id = msg.protocol_id;
            let n = msg.data.len().min(DATA_LEN);
            raw.data[..n].copy_from_slice(&msg.data[..n]);
            raw.data_size = n as u32;
        }
        let mut id = 0u32;
        let rc = unsafe { f(channel_id, filter_type, &mut m, &mut p, &mut fc, &mut id) };
        (self.note(rc), id)
    }

    pub fn stop_filter(&self, channel_id: u32, filter_id: u32) -> u32 {
        match self.sym::<FnTwoIds>(b"PassThruStopMsgFilter\0") {
            Some(f) => self.note(unsafe { f(channel_id, filter_id) }),
            None => err::ERR_NOT_SUPPORTED_ID,
        }
    }

    pub fn start_periodic(&self, channel_id: u32, msg: &j2534::Msg, interval: u32) -> (u32, u32) {
        let Some(f) = self.sym::<FnStartPeriodic>(b"PassThruStartPeriodicMsg\0") else {
            return (err::ERR_NOT_SUPPORTED_ID, 0);
        };
        let mut raw = PassThruMsgRaw::default();
        raw.protocol_id = msg.protocol_id;
        let n = msg.data.len().min(DATA_LEN);
        raw.data[..n].copy_from_slice(&msg.data[..n]);
        raw.data_size = n as u32;
        let mut id = 0u32;
        let rc = unsafe { f(channel_id, &mut raw, &mut id, interval) };
        (self.note(rc), id)
    }

    pub fn stop_periodic(&self, channel_id: u32, msg_id: u32) -> u32 {
        match self.sym::<FnTwoIds>(b"PassThruStopPeriodicMsg\0") {
            Some(f) => self.note(unsafe { f(channel_id, msg_id) }),
            None => err::ERR_NOT_SUPPORTED_ID,
        }
    }

    pub fn set_programming_voltage(&self, device_id: u32, pin: u32, mv: u32) -> u32 {
        match self.sym::<FnProgVoltage>(b"PassThruSetProgrammingVoltage\0") {
            Some(f) => self.note(unsafe { f(device_id, pin, mv) }),
            None => err::ERR_NOT_SUPPORTED_ID,
        }
    }

    pub fn read_version(&self, device_id: u32) -> (String, String, String) {
        let Some(f) = self.sym::<FnReadVersion>(b"PassThruReadVersion\0") else {
            return (String::new(), String::new(), String::new());
        };
        let mut fw = [0 as c_char; 80];
        let mut dll = [0 as c_char; 80];
        let mut api = [0 as c_char; 80];
        unsafe { f(device_id, fw.as_mut_ptr(), dll.as_mut_ptr(), api.as_mut_ptr()) };
        unsafe {
            (
                CStr::from_ptr(fw.as_ptr()).to_string_lossy().into_owned(),
                CStr::from_ptr(dll.as_ptr()).to_string_lossy().into_owned(),
                CStr::from_ptr(api.as_ptr()).to_string_lossy().into_owned(),
            )
        }
    }

    pub fn ioctl(&self, channel_id: u32, ioctl_id: u32, input: &[u8]) -> Vec<u8> {
        let Some(f) = self.sym::<FnIoctl>(b"PassThruIoctl\0") else {
            return Vec::new();
        };
        let mut in_buf = input.to_vec();
        let mut out = vec![0u8; 64];
        let in_ptr = if in_buf.is_empty() {
            std::ptr::null_mut()
        } else {
            in_buf.as_mut_ptr() as *mut c_void
        };
        let rc = unsafe { f(channel_id, ioctl_id, in_ptr, out.as_mut_ptr() as *mut c_void) };
        if self.note(rc) != 0 {
            return Vec::new();
        }
        out
    }
}

/// J2534 RPC zarfını vendor çağrısına çevirir.
pub fn dispatch(api: &PassThruApi, env: &J2534Envelope) -> J2534Reply {
    let err_reply = |code: u32| J2534Reply::Error { code, message: api.last_error() };
    match &env.payload {
        J2534Call::Open { name } => {
            let _ = name;
            match api.open() {
                0 => J2534Reply::DeviceId { device_id: 1 },
                c => err_reply(c),
            }
        }
        J2534Call::Close { device_id } => match api.close(*device_id) {
            0 => J2534Reply::Ok,
            c => err_reply(c),
        },
        J2534Call::Connect { device_id, protocol_id, flags, baud_rate } => {
            let (code, ch) = api.connect(*device_id, *protocol_id, *flags, *baud_rate);
            if code == 0 {
                J2534Reply::ChannelId { channel_id: ch }
            } else {
                err_reply(code)
            }
        }
        J2534Call::Disconnect { channel_id } => match api.disconnect(*channel_id) {
            0 => J2534Reply::Ok,
            c => err_reply(c),
        },
        J2534Call::WriteMsgs { channel_id, msg, timeout_ms } => {
            match api.write_msg(*channel_id, msg, *timeout_ms) {
                0 => J2534Reply::Ok,
                c => err_reply(c),
            }
        }
        J2534Call::ReadMsgs { channel_id, max_msgs, timeout_ms } => {
            let msgs = api.read_msgs(*channel_id, *max_msgs, *timeout_ms);
            if msgs.is_empty() {
                err_reply(err::ERR_BUFFER_EMPTY)
            } else {
                J2534Reply::Msgs { msgs }
            }
        }
        J2534Call::StartMsgFilter { channel_id, filter_type, mask, pattern, flow_control } => {
            let (code, id) = api.start_filter(*channel_id, *filter_type, mask, pattern, flow_control);
            if code == 0 {
                J2534Reply::FilterId { filter_id: id }
            } else {
                err_reply(code)
            }
        }
        J2534Call::StopMsgFilter { channel_id, filter_id } => {
            match api.stop_filter(*channel_id, *filter_id) {
                0 => J2534Reply::Ok,
                c => err_reply(c),
            }
        }
        J2534Call::StartPeriodicMsg { channel_id, msg, interval_ms } => {
            let (code, id) = api.start_periodic(*channel_id, msg, *interval_ms);
            if code == 0 {
                J2534Reply::MsgId { msg_id: id }
            } else {
                err_reply(code)
            }
        }
        J2534Call::StopPeriodicMsg { channel_id, msg_id } => {
            match api.stop_periodic(*channel_id, *msg_id) {
                0 => J2534Reply::Ok,
                c => err_reply(c),
            }
        }
        J2534Call::SetProgrammingVoltage { device_id, pin, voltage_mv } => {
            match api.set_programming_voltage(*device_id, *pin, *voltage_mv) {
                0 => J2534Reply::Ok,
                c => err_reply(c),
            }
        }
        J2534Call::Ioctl { channel_id, ioctl_id, input } => {
            let data = api.ioctl(*channel_id, *ioctl_id, input);
            J2534Reply::IoctlData { data }
        }
        J2534Call::ReadVersion { device_id } => {
            let (firmware, dll, api_v) = api.read_version(*device_id);
            J2534Reply::Version { firmware, dll, api: api_v }
        }
        J2534Call::GetLastError => J2534Reply::Error {
            code: err::ERR_FAILED,
            message: api.last_error(),
        },
    }
}

/// Sahte vendor için bekleyen yanıt kuyruğu yardımcı tipi (test/fake crate'leri kullanır).
pub type ReplyQueue = Mutex<VecDeque<Vec<u8>>>;

/// Kayıtlı J2534 PassThru 04.04 cihazları (`HKLM\SOFTWARE\[WOW6432Node\]PassThruSupport.04.04`).
/// Ad + FunctionLibrary (DLL) döner. Windows dışında boş liste.
pub fn j2534_devices() -> Vec<String> {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_LOCAL_MACHINE;
        let mut out: Vec<String> = Vec::new();
        for path in [
            "SOFTWARE\\WOW6432Node\\PassThruSupport.04.04",
            "SOFTWARE\\PassThruSupport.04.04",
        ] {
            let Ok(key) = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path) else {
                continue;
            };
            for name in key.enum_keys().flatten() {
                let dll: String = key
                    .open_subkey(&name)
                    .and_then(|k| k.get_value("FunctionLibrary"))
                    .unwrap_or_default();
                out.push(if dll.is_empty() {
                    name
                } else {
                    format!("{name} ({})", dll.rsplit('\\').next().unwrap_or(&dll))
                });
            }
        }
        out.sort();
        out.dedup();
        out
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}
