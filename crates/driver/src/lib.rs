//! D-PDU entegrasyonu: root XML kurulumu (alias/mask/restore) + Windows registry erişimi.

pub mod xml;

pub use xml::*;

use anyhow::{anyhow, bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
}

#[derive(Debug, Clone)]
pub struct Loaded {
    pub path: PathBuf,
    pub text: String,
    pub encoding: Encoding,
}

pub fn load(path: impl AsRef<Path>) -> Result<Loaded> {
    let path = path.as_ref().to_path_buf();
    let raw = fs::read(&path).with_context(|| format!("okunamadı: {}", path.display()))?;
    let (text, encoding) = decode(&raw);
    Ok(Loaded { path, text, encoding })
}

pub fn decode(raw: &[u8]) -> (String, Encoding) {
    if raw.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = raw[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        (String::from_utf16_lossy(&units), Encoding::Utf16Le)
    } else if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (String::from_utf8_lossy(&raw[3..]).into_owned(), Encoding::Utf8Bom)
    } else {
        (String::from_utf8_lossy(raw).into_owned(), Encoding::Utf8)
    }
}

pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => {
            let mut v = vec![0xEF, 0xBB, 0xBF];
            v.extend_from_slice(text.as_bytes());
            v
        }
        Encoding::Utf16Le => {
            let mut v = vec![0xFF, 0xFE];
            for u in text.encode_utf16() {
                v.extend_from_slice(&u.to_le_bytes());
            }
            v
        }
    }
}

/// Aynı klasörde zaman damgalı yedek alır (ilk yedek korunur: `.bak` zaten varsa atlanır).
pub fn backup(path: &Path) -> Result<Option<PathBuf>> {
    let bak = path.with_extension(format!(
        "{}bak",
        path.extension()
            .map(|e| format!("{}.", e.to_string_lossy()))
            .unwrap_or_default()
    ));
    if bak.exists() {
        return Ok(Some(bak));
    }
    fs::copy(path, &bak).with_context(|| format!("yedek alınamadı: {}", bak.display()))?;
    Ok(Some(bak))
}

/// XML dosyasına kurulum uygular (yazmadan). `dry_run` ise dosyaya dokunmaz.
pub fn install_in_file(path: &Path, spec: &InstallSpec, dry_run: bool) -> Result<(String, InstallReport)> {
    let loaded = load(path)?;
    let (new_xml, report) = install(&loaded.text, spec)?;
    if !dry_run && new_xml != loaded.text {
        backup(path)?;
        fs::write(path, encode(&new_xml, loaded.encoding))
            .with_context(|| format!("yazılamadı: {}", path.display()))?;
    }
    Ok((new_xml, report))
}

pub fn restore_in_file(path: &Path, dry_run: bool) -> Result<(String, usize)> {
    let loaded = load(path)?;
    let bak = path.with_extension(format!(
        "{}bak",
        path.extension()
            .map(|e| format!("{}.", e.to_string_lossy()))
            .unwrap_or_default()
    ));

    // 1) Tercih: dosyanın İÇİNDEKİ işaretçilerden birebir söküm (kurulumun tam tersi).
    //    `.bak` bayat olabilir (eski tarihli yedek) ve arada eklenmiş sağlayıcıları kaybettirir.
    let has_markers = loaded.text.contains(crate::xml::BACKUP_BEGIN)
        || loaded.text.contains(crate::xml::OURS_MARK);
    if has_markers {
        let (new_xml, count) = restore(&loaded.text);
        if !dry_run && new_xml != loaded.text {
            fs::write(path, encode(&new_xml, loaded.encoding))
                .with_context(|| format!("yazılamadı: {}", path.display()))?;
        }
        return Ok((new_xml, count));
    }

    // 2) İşaret yok: yalnız dosya hâlâ bizim izlerimizi taşıyorsa `.bak`a düş.
    //    Dosya temizken `.bak` BAYAT olabilir (aylar önceki kurulum) ve onu yazmak
    //    arada eklenmiş sağlayıcıları kaybettirir → dokunma.
    let dirty = ["REMOTE_UDS", "PDUAPI_Remote", "uzak-tuner"]
        .iter()
        .any(|pat| loaded.text.contains(pat));
    if dirty && bak.exists() {
        let original = load(&bak)?;
        if !dry_run && original.text != loaded.text {
            fs::copy(&bak, path)
                .with_context(|| format!("yedekten geri yazılamadı: {}", path.display()))?;
        }
        let n = original.text.matches("<SHORT_NAME>").count();
        return Ok((original.text, n));
    }

    // 3) İkisi de yok: zaten temiz
    Ok((loaded.text, 0))
}

/// Proxy DLL yolunu bulur (kurulum sırasında kullanılır).
pub fn locate_proxy_dll() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().ok_or_else(|| anyhow!("exe klasörü yok"))?;
    for name in ["PDUAPI_Remote_x64.dll", "PDUAPI_Remote_x86.dll"] {
        let p = dir.join(name);
        if p.exists() {
            return Ok(p);
        }
    }
    // geliştirme sırasında: target/<profil>/PDUAPI_Remote_x64.dll
    for cand in ["target/debug", "target/release"] {
        let p = dir.join(cand).join("PDUAPI_Remote_x64.dll");
        if p.exists() {
            return Ok(p);
        }
    }
    bail!("PDUAPI_Remote_x64.dll bulunamadı (exe klasörüne koyun)")
}

// ---------------------------------------------------------------------------
// Windows registry
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub mod registry {
    use super::*;
    use winreg::enums::*;
    use winreg::RegKey;

    pub const KEY: &str = r"SOFTWARE\D-PDU API";
    pub const VALUE: &str = "Root File";

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum View {
        X64,
        X86,
    }

    impl View {
        pub fn flag(self) -> u32 {
            match self {
                View::X64 => KEY_WOW64_64KEY,
                View::X86 => KEY_WOW64_32KEY,
            }
        }
        pub fn label(self) -> &'static str {
            match self {
                View::X64 => "x64",
                View::X86 => "x86",
            }
        }
        pub fn all() -> [View; 2] {
            [View::X64, View::X86]
        }
    }

    pub fn root_file(view: View) -> Option<String> {
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(KEY, KEY_READ | view.flag())
            .ok()?
            .get_value::<String, _>(VALUE)
            .ok()
    }

    pub fn set_root_file(view: View, path: &str) -> Result<()> {
        let key = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(KEY, KEY_SET_VALUE | view.flag())
            .with_context(|| format!("HKLM\\{KEY} ({}) açılamadı — yönetici gerekir", view.label()))?;
        key.set_value(VALUE, &path.to_string())
            .with_context(|| format!("Root File yazılamadı ({})", view.label()))?;
        Ok(())
    }

    pub fn is_elevated() -> bool {
        // Basit yoklama: HKLM anahtarına yazma izni var mı?
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(KEY, KEY_SET_VALUE | KEY_WOW64_64KEY)
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    fn tmpdir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "ut-drv-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Bayat `.bak` + TEMİZ dosya → restore dokunmamalı.
    #[test]
    fn stale_bak_does_not_overwrite_clean_root_xml() {
        let d = tmpdir("stale");
        let xml = d.join("rdf64.xml");
        let bak = d.join("rdf64.xml.bak");
        let clean = "<?xml version=\"1.0\"?>\n<MVCI_PDU_API_ROOT><MVCI_PDU_API><SHORT_NAME>VW_D_PDU_API_OS</SHORT_NAME></MVCI_PDU_API></MVCI_PDU_API_ROOT>\n";
        let stale = "<?xml version=\"1.0\"?>\n<MVCI_PDU_API_ROOT><MVCI_PDU_API><SHORT_NAME>ESKI</SHORT_NAME></MVCI_PDU_API></MVCI_PDU_API_ROOT>\n";
        std::fs::write(&xml, clean).unwrap();
        std::fs::write(&bak, stale).unwrap();

        let (out, n) = super::restore_in_file(&xml, false).unwrap();
        assert_eq!(n, 0);
        assert_eq!(out, clean);
        assert_eq!(std::fs::read_to_string(&xml).unwrap(), clean, "temiz dosya bozulmamalı");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Bizim izlerimiz var ama işaretçi yok → `.bak`tan geri yazılır.
    #[test]
    fn dirty_root_xml_without_markers_falls_back_to_bak() {
        let d = tmpdir("dirty");
        let xml = d.join("rdf64.xml");
        let bak = d.join("rdf64.xml.bak");
        let original = "<?xml version=\"1.0\"?>\n<MVCI_PDU_API_ROOT><MVCI_PDU_API><SHORT_NAME>VW_D_PDU_API_OS</SHORT_NAME></MVCI_PDU_API></MVCI_PDU_API_ROOT>\n";
        let dirty = original.replace("SHORT_NAME>VW_D_PDU_API_OS", "SHORT_NAME>REMOTE_UDS_D_PDU_API");
        std::fs::write(&xml, &dirty).unwrap();
        std::fs::write(&bak, original).unwrap();

        let (_out, n) = super::restore_in_file(&xml, false).unwrap();
        assert_eq!(n, 1);
        assert_eq!(std::fs::read_to_string(&xml).unwrap(), original);
        let _ = std::fs::remove_dir_all(&d);
    }

    use super::*;

    const SAMPLE: &str = r#"<MVCI_PDU_API_ROOT MVCI_PART2_STANDARD_VERSION="2.2.0">
  <MVCI_PDU_API FILE_VERSION="1.0.0">
    <SHORT_NAME>VW_D_PDU_API_OE</SHORT_NAME>
    <LIBRARY_FILE>file:///C:/VW/PDUAPI_VW.dll</LIBRARY_FILE>
  </MVCI_PDU_API>
</MVCI_PDU_API_ROOT>
"#;

    fn temp_path(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("ut-driver-{tag}-{}.xml", std::process::id()));
        p
    }

    #[test]
    fn utf16_roundtrip_encoding() {
        let text = "<?xml version=\"1.0\"?><a>ş</a>";
        let bytes = encode(text, Encoding::Utf16Le);
        let (back, enc) = decode(&bytes);
        assert_eq!(enc, Encoding::Utf16Le);
        assert_eq!(back, text);
    }

    #[test]
    fn file_install_and_restore_roundtrip() {
        let path = temp_path("rt");
        fs::write(&path, SAMPLE).unwrap();
        let spec = InstallSpec::new("C:\\UT\\PDUAPI_Remote_x64.dll");

        let (xml, report) = install_in_file(&path, &spec, false).unwrap();
        assert!(xml.contains("PDUAPI_Remote_x64.dll"));
        assert!(report.changed.contains(&"VW_D_PDU_API_OE".to_string()));
        assert!(path.with_extension("xml.bak").exists(), "yedek alınmalı");

        let on_disk = fs::read_to_string(&path).unwrap();
        assert!(on_disk.contains("PDUAPI_Remote_x64.dll"));

        let (restored, n) = restore_in_file(&path, false).unwrap();
        assert!(n >= 1);
        assert!(!restored.contains("PDUAPI_Remote_x64.dll"));
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(path.with_extension("xml.bak"));
    }

    #[test]
    fn dry_run_does_not_touch_file() {
        let path = temp_path("dry");
        fs::write(&path, SAMPLE).unwrap();
        let spec = InstallSpec::new("C:\\UT\\PDUAPI_Remote_x64.dll");
        let (xml, _) = install_in_file(&path, &spec, true).unwrap();
        assert!(xml.contains("PDUAPI_Remote_x64.dll"));
        assert_eq!(fs::read_to_string(&path).unwrap(), SAMPLE);
        let _ = fs::remove_file(&path);
    }
}
