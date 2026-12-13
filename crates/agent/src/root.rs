//! `pdu_api_root.xml` keşfi: kayıtlı provider'lar, DLL yolu ve bitliği.

use crate::pe::{bitness, Bitness};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Provider {
    pub short_name: String,
    pub library_uri: String,
    pub path: PathBuf,
    pub bitness: Option<Bitness>,
    pub exists: bool,
}

impl Provider {
    pub fn loadable_here(&self) -> bool {
        self.exists && self.bitness.map(|b| b.host()).unwrap_or(false)
    }
    pub fn summary(&self) -> String {
        format!(
            "{} · {} · {} · {}",
            self.short_name,
            self.bitness.map(|b| b.label()).unwrap_or("?"),
            if self.exists { "var" } else { "YOK" },
            self.path.display()
        )
    }
}

/// Registry'de kayıtlı root dosyalarının yolları (yoksa boş).
pub fn registered_roots() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        for view in ut_driver::registry::View::all() {
            if let Some(p) = ut_driver::registry::root_file(view) {
                let path = PathBuf::from(ut_driver::uri_to_path(&p));
                if !out.contains(&path) {
                    out.push(path);
                }
            }
        }
    }
    out
}

/// Root XML'den provider listesi.
pub fn providers_from_xml(path: &Path) -> anyhow::Result<Vec<Provider>> {
    let loaded = ut_driver::load(path)?;
    Ok(ut_driver::blocks(&loaded.text)
        .into_iter()
        .map(|b| {
            let p = PathBuf::from(ut_driver::uri_to_path(&b.library_file));
            let exists = p.exists();
            let bit = if exists { bitness(&p) } else { None };
            Provider {
                short_name: b.short_name,
                library_uri: b.library_file,
                path: p,
                bitness: bit,
                exists,
            }
        })
        .collect())
}

/// Tüm kayıtlı root'ları tarar; verilen yol varsa yalnız onu.
pub fn discover(explicit: Option<&Path>) -> Vec<Provider> {
    let roots = match explicit {
        Some(p) => vec![p.to_path_buf()],
        None => registered_roots(),
    };
    let mut out = Vec::new();
    for r in roots {
        if let Ok(mut v) = providers_from_xml(&r) {
            out.append(&mut v);
        }
    }
    out
}

/// Ada göre provider bul (ör. `EDIC_D_PDU_API_OS`).
pub fn find<'a>(list: &'a [Provider], name: &str) -> Option<&'a Provider> {
    list.iter().find(|p| p.short_name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_attribute_style_root() {
        let mut p = std::env::temp_dir();
        p.push(format!("ut-root-{}.xml", std::process::id()));
        std::fs::write(
            &p,
            r#"<?xml version="1.0"?>
<MVCI_PDU_API_ROOT MVCI_PART2_STANDARD_VERSION="2.2.0">
  <MVCI_PDU_API>
    <SHORT_NAME>TEST_API</SHORT_NAME>
    <LIBRARY_FILE URI="file:/C:/Windows/System32/kernel32.dll"/>
  </MVCI_PDU_API>
</MVCI_PDU_API_ROOT>"#,
        )
        .unwrap();
        let list = providers_from_xml(&p).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].short_name, "TEST_API");
        assert!(list[0].exists, "kernel32 her zaman vardır");
        assert_eq!(list[0].bitness, Some(Bitness::X64));
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn missing_library_is_reported() {
        let mut p = std::env::temp_dir();
        p.push(format!("ut-root2-{}.xml", std::process::id()));
        std::fs::write(
            &p,
            r#"<MVCI_PDU_API_ROOT><MVCI_PDU_API><SHORT_NAME>X</SHORT_NAME>
<LIBRARY_FILE URI="file:/C:/yok/boyle/bir.dll"/></MVCI_PDU_API></MVCI_PDU_API_ROOT>"#,
        )
        .unwrap();
        let list = providers_from_xml(&p).unwrap();
        assert!(!list[0].exists);
        assert_eq!(list[0].bitness, None);
        let _ = std::fs::remove_file(p);
    }
}
