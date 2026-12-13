//! Ajan tarafı: D-PDU provider keşfi, PE bitliği ve vendor DLL yükleme.

pub mod dispatch;
pub mod doip;
pub mod helper;
pub mod passthru;
pub mod pe;
pub mod root;
pub mod vendor;

pub use pe::{bitness, Bitness};
pub use root::{discover, find, providers_from_xml, registered_roots, Provider};
pub use dispatch::dispatch;
pub use helper::HelperClient;
pub use doip::DoipLink;
pub use passthru::PassThruApi;
pub use vendor::VendorApi;

/// Yüklenebilir (bitlik uyumlu) ilk sağlayıcıyı seçer.
pub fn pick_loadable(list: &[Provider]) -> Option<&Provider> {
    list.iter().find(|p| p.loadable_here())
}

/// Özet metin (GUI/log için).
pub fn describe(list: &[Provider]) -> String {
    if list.is_empty() {
        return "kayıtlı D-PDU provider yok".to_string();
    }
    let mut s = String::new();
    for p in list {
        s.push_str(&format!(
            "{} · {} · {} · {}\n",
            p.short_name,
            p.bitness.map(|b| b.label()).unwrap_or("?"),
            if p.exists { "var" } else { "YOK" },
            p.path.display()
        ));
    }
    s
}
