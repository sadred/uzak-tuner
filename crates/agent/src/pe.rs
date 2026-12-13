//! PE başlığından mimari (bitlik) okuma — vendor DLL'i yüklemeden önce gerekir.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bitness {
    X86,
    X64,
}

impl Bitness {
    pub fn label(self) -> &'static str {
        match self {
            Bitness::X86 => "x86",
            Bitness::X64 => "x64",
        }
    }
    pub fn host(self) -> bool {
        cfg!(target_pointer_width = "64") && self == Bitness::X64
            || cfg!(target_pointer_width = "32") && self == Bitness::X86
    }
}

/// DOS başlığı → PE imzası → Machine alanı. Hatalı/eksik dosyada `None`.
pub fn bitness(path: impl AsRef<Path>) -> Option<Bitness> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 0x40 || &data[0..2] != b"MZ" {
        return None;
    }
    let e_lfanew = u32::from_le_bytes(data[0x3C..0x40].try_into().ok()?) as usize;
    if data.len() < e_lfanew + 6 {
        return None;
    }
    if &data[e_lfanew..e_lfanew + 4] != b"PE\0\0" {
        return None;
    }
    let machine = u16::from_le_bytes(data[e_lfanew + 4..e_lfanew + 6].try_into().ok()?);
    match machine {
        0x014C => Some(Bitness::X86),
        0x8664 => Some(Bitness::X64),
        0xAA64 => None, // ARM64: D-PDU dünyasında beklenmez
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_exe_bitness_is_known() {
        let exe = std::env::current_exe().unwrap();
        let b = bitness(&exe).expect("exe PE olmalı");
        assert!(b.host(), "test süreci kendi mimarisini görmeli");
    }

    #[test]
    fn garbage_is_none() {
        let mut p = std::env::temp_dir();
        p.push(format!("ut-pe-{}.bin", std::process::id()));
        std::fs::write(&p, b"not a pe file").unwrap();
        assert_eq!(bitness(&p), None);
        let _ = std::fs::remove_file(p);
    }
}
