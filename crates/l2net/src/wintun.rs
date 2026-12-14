//! `wintun.dll` FFI sarmalayıcısı (Wintun 0.14 API).
//!
//! Bu modül **sürücü kurmaz**: yalnız var olan `wintun.dll`'i yükler. `WintunCreateAdapter`
//! çağrısı ilk kez yapıldığında Wintun kendi imzalı çekirdek sürücüsünü sisteme kurar; bu
//! makinede çekirdek sürücü kurulmadığı için gerçek mod `--dry-run` ile sınanır.
//!
//! Tüm işlevler yüklenemezse `WintunApi::load` eksik adları tek tek bildirir (sessiz başarı yok).

use std::ffi::c_void;
use std::path::Path;

pub const WINTUN_DLL: &str = "wintun.dll";
pub const WINTUN_VERSION: &str = "0.14.1";

/// Wintun'un tanıdığı tünel tipleri.
pub const TUNNEL_TYPE_UZAK_TUNER: &str = "UzakTunerDoIP";

type FnCreateAdapter =
    unsafe extern "system" fn(*const u16, *const u16, *const c_void) -> *mut c_void;
type FnOpenAdapter = unsafe extern "system" fn(*const u16) -> *mut c_void;
type FnCloseAdapter = unsafe extern "system" fn(*mut c_void);
type FnStartSession = unsafe extern "system" fn(*mut c_void, u32) -> *mut c_void;
type FnEndSession = unsafe extern "system" fn(*mut c_void);
type FnReceivePacket = unsafe extern "system" fn(*mut c_void, *mut u32) -> *mut u8;
type FnReleaseReceivePacket = unsafe extern "system" fn(*mut c_void, *const u8);
type FnAllocateSendPacket = unsafe extern "system" fn(*mut c_void, u32) -> *mut u8;
type FnSendPacket = unsafe extern "system" fn(*mut c_void, *const u8);
type FnGetRunningDriverVersion = unsafe extern "system" fn() -> u32;
type FnGetAdapterLuid = unsafe extern "system" fn(*mut c_void, *mut u64);

/// Wintun işlevleri (eksik olanlar `None`).
pub struct WintunApi {
    /// DLL tutamağı okunmaz ama alan **tutulmalı**: düşerse işlev işaretçileri ölür.
    #[allow(dead_code)]
    lib: libloading::Library,
    create_adapter: Option<FnCreateAdapter>,
    open_adapter: Option<FnOpenAdapter>,
    close_adapter: Option<FnCloseAdapter>,
    start_session: Option<FnStartSession>,
    end_session: Option<FnEndSession>,
    receive_packet: Option<FnReceivePacket>,
    release_receive_packet: Option<FnReleaseReceivePacket>,
    allocate_send_packet: Option<FnAllocateSendPacket>,
    send_packet: Option<FnSendPacket>,
    running_version: Option<FnGetRunningDriverVersion>,
    adapter_luid: Option<FnGetAdapterLuid>,
    pub path: std::path::PathBuf,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl WintunApi {
    /// DLL'i yükler; eksik işlev varsa hata listesi döner.
    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let lib = unsafe { libloading::Library::new(&path) }
            .map_err(|e| anyhow::anyhow!("wintun.dll yüklenemedi ({}): {e}", path.display()))?;
        let get = |name: &[u8]| -> Option<*mut c_void> {
            unsafe { lib.get::<*mut c_void>(name).ok().map(|s| *s) }
        };
        Ok(Self {
            create_adapter: get(b"WintunCreateAdapter\0").map(|p| unsafe { std::mem::transmute(p) }),
            open_adapter: get(b"WintunOpenAdapter\0").map(|p| unsafe { std::mem::transmute(p) }),
            close_adapter: get(b"WintunCloseAdapter\0").map(|p| unsafe { std::mem::transmute(p) }),
            start_session: get(b"WintunStartSession\0").map(|p| unsafe { std::mem::transmute(p) }),
            end_session: get(b"WintunEndSession\0").map(|p| unsafe { std::mem::transmute(p) }),
            receive_packet: get(b"WintunReceivePacket\0")
                .map(|p| unsafe { std::mem::transmute(p) }),
            release_receive_packet: get(b"WintunReleaseReceivePacket\0")
                .map(|p| unsafe { std::mem::transmute(p) }),
            allocate_send_packet: get(b"WintunAllocateSendPacket\0")
                .map(|p| unsafe { std::mem::transmute(p) }),
            send_packet: get(b"WintunSendPacket\0").map(|p| unsafe { std::mem::transmute(p) }),
            running_version: get(b"WintunGetRunningDriverVersion\0")
                .map(|p| unsafe { std::mem::transmute(p) }),
            adapter_luid: get(b"WintunGetAdapterLUID\0")
                .map(|p| unsafe { std::mem::transmute(p) }),
            lib,
            path,
        })
    }

    /// Hangi işlevler var, hangileri yok — rapor için.
    pub fn missing(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.create_adapter.is_none() {
            v.push("WintunCreateAdapter");
        }
        if self.open_adapter.is_none() {
            v.push("WintunOpenAdapter");
        }
        if self.close_adapter.is_none() {
            v.push("WintunCloseAdapter");
        }
        if self.start_session.is_none() {
            v.push("WintunStartSession");
        }
        if self.end_session.is_none() {
            v.push("WintunEndSession");
        }
        if self.receive_packet.is_none() {
            v.push("WintunReceivePacket");
        }
        if self.release_receive_packet.is_none() {
            v.push("WintunReleaseReceivePacket");
        }
        if self.allocate_send_packet.is_none() {
            v.push("WintunAllocateSendPacket");
        }
        if self.send_packet.is_none() {
            v.push("WintunSendPacket");
        }
        v
    }

    pub fn complete(&self) -> bool {
        self.missing().is_empty()
    }

    /// Sürücü sürümü (0x00MMmmpp) — yalnız sürücü kuruluysa anlamlı.
    pub fn driver_version(&self) -> Option<String> {
        let f = self.running_version?;
        let v = unsafe { f() };
        if v == 0 {
            return None;
        }
        Some(format!("{}.{}.{}", v >> 16, (v >> 8) & 0xFF, v & 0xFF))
    }

    pub fn adapter_luid(&self, adapter: *mut c_void) -> Option<u64> {
        let f = self.adapter_luid?;
        let mut luid = 0u64;
        unsafe { f(adapter, &mut luid) };
        Some(luid)
    }

    /// Adaptör oluşturur. **Dikkat:** ilk çağrı Wintun sürücüsünü kurar (yönetici gerekir).
    pub fn create_adapter(&self, name: &str) -> anyhow::Result<*mut c_void> {
        let f = self
            .create_adapter
            .ok_or_else(|| anyhow::anyhow!("WintunCreateAdapter yok"))?;
        let n = wide(name);
        let t = wide(TUNNEL_TYPE_UZAK_TUNER);
        let h = unsafe { f(n.as_ptr(), t.as_ptr(), std::ptr::null()) };
        if h.is_null() {
            return Err(anyhow::anyhow!(
                "adaptör oluşturulamadı (yönetici ya da sürücü izni gerekli)"
            ));
        }
        Ok(h)
    }

    pub fn open_adapter(&self, name: &str) -> anyhow::Result<*mut c_void> {
        let f = self.open_adapter.ok_or_else(|| anyhow::anyhow!("WintunOpenAdapter yok"))?;
        let n = wide(name);
        let h = unsafe { f(n.as_ptr()) };
        if h.is_null() {
            return Err(anyhow::anyhow!("var olan adaptör açılamadı: {name}"));
        }
        Ok(h)
    }

    pub fn close_adapter(&self, adapter: *mut c_void) {
        if let Some(f) = self.close_adapter {
            unsafe { f(adapter) };
        }
    }

    pub fn start_session(&self, adapter: *mut c_void, capacity: u32) -> anyhow::Result<*mut c_void> {
        let f = self.start_session.ok_or_else(|| anyhow::anyhow!("WintunStartSession yok"))?;
        let h = unsafe { f(adapter, capacity) };
        if h.is_null() {
            return Err(anyhow::anyhow!("Wintun oturumu açılamadı"));
        }
        Ok(h)
    }

    pub fn end_session(&self, session: *mut c_void) {
        if let Some(f) = self.end_session {
            unsafe { f(session) };
        }
    }

    /// Bir paket alır (yoksa `None`). Dönen işaretçi `release_receive_packet` ile bırakılmalı.
    pub fn receive(&self, session: *mut c_void) -> Option<(*mut u8, usize)> {
        let f = self.receive_packet?;
        let mut size = 0u32;
        let p = unsafe { f(session, &mut size) };
        if p.is_null() {
            return None;
        }
        Some((p, size as usize))
    }

    pub fn release_receive(&self, session: *mut c_void, packet: *mut u8) {
        if let Some(f) = self.release_receive_packet {
            unsafe { f(session, packet as *const u8) };
        }
    }

    pub fn allocate_send(&self, session: *mut c_void, size: usize) -> Option<*mut u8> {
        let f = self.allocate_send_packet?;
        let p = unsafe { f(session, size as u32) };
        if p.is_null() {
            None
        } else {
            Some(p)
        }
    }

    pub fn send(&self, session: *mut c_void, packet: *mut u8) {
        if let Some(f) = self.send_packet {
            unsafe { f(session, packet as *const u8) };
        }
    }
}

/// Sistemde aranacak `wintun.dll` konumları.
pub fn search_paths(app_dir: Option<&Path>) -> Vec<std::path::PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = app_dir {
        v.push(d.join(WINTUN_DLL));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            let p = d.join(WINTUN_DLL);
            if !v.contains(&p) {
                v.push(p);
            }
        }
    }
    if let Ok(sys) = std::env::var("SystemRoot") {
        v.push(Path::new(&sys).join("System32").join(WINTUN_DLL));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_paths_include_system32() {
        let v = search_paths(None);
        assert!(v.iter().any(|p| p.to_string_lossy().contains("System32")));
        assert!(v.iter().all(|p| p.ends_with(WINTUN_DLL)));
    }

    #[test]
    fn missing_dll_reports_clearly() {
        match WintunApi::load(r"C:\nonexistent\wintun.dll") {
            Ok(_) => panic!("olmayan DLL yüklendi?!"),
            Err(e) => assert!(e.to_string().contains("wintun.dll yüklenemedi")),
        }
    }

    #[test]
    fn wide_encoding_is_nul_terminated() {
        let w = wide("Deneme");
        assert_eq!(w.last(), Some(&0u16));
        assert_eq!(w.len(), 7);
    }
}
