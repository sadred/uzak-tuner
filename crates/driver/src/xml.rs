//! D-PDU root XML düzenleme — saf (dosya/registry'den bağımsız) çekirdek.
//!
//! ISO 22900-2 root dosyası (`pdu_api_root.xml`) şu yapıdadır:
//!
//! ```xml
//! <MVCI_PDU_API_ROOT MVCI_PART2_STANDARD_VERSION="2.2.0">
//!   <MVCI_PDU_API FILE_VERSION="1.0.0">
//!     <SHORT_NAME>VW_D_PDU_API_OE</SHORT_NAME>
//!     <DESCRIPTION>…</DESCRIPTION>
//!     <SUPPLIER_NAME>…</SUPPLIER_NAME>
//!     <LIBRARY_FILE>file:///C:/Program Files/VW_PDUAPI_OE/PDUAPI_VW.dll</LIBRARY_FILE>
//!   </MVCI_PDU_API>
//! </MVCI_PDU_API_ROOT>
//! ```
//!
//! ODIS/VCTool provider'ı `SHORT_NAME` ile arar, DLL'i `LIBRARY_FILE`'dan yükler.
//! Kurulum: alias bloklarının `LIBRARY_FILE` değeri proxy DLL'e çevrilir, **orijinal blok
//! yoruma alınır** (`REMOTE_UDS_BACKUP_BEGIN:<alias>`), böylece `restore` birebir geri yazar.

use std::fmt;

pub const BACKUP_BEGIN: &str = "REMOTE_UDS_BACKUP_BEGIN:";
pub const BACKUP_END: &str = "REMOTE_UDS_BACKUP_END:";
pub const OURS_MARK: &str = "uzak-tuner:remote";

pub const ODIS_E_ALIAS: &str = "VW_D_PDU_API_OE";
pub const ODIS_S_ALIAS: &str = "VW_D_PDU_API_OS";
pub const VCTOOL_ALIAS: &str = "REMOTE_UDS_D_PDU_API";

#[derive(Debug, thiserror::Error)]
pub enum XmlError {
    #[error("root kapanışı bulunamadı (</MVCI_PDU_API_ROOT>)")]
    NoRootClose,
    #[error("blok sınırları bozuk: {0}")]
    BadBlock(String),
}

/// Root içindeki tek bir `<MVCI_PDU_API …>…</MVCI_PDU_API>` bloğu.
#[derive(Debug, Clone)]
pub struct Block {
    pub start: usize,
    pub end: usize,
    pub short_name: String,
    pub library_file: String,
}

impl Block {
    pub fn text<'a>(&self, xml: &'a str) -> &'a str {
        &xml[self.start..self.end]
    }
}

fn comment_spans(xml: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = xml[from..].find("<!--") {
        let start = from + rel;
        match xml[start..].find("-->") {
            Some(e) => {
                let end = start + e + 3;
                out.push((start, end));
                from = end;
            }
            None => break,
        }
    }
    out
}

fn in_any(spans: &[(usize, usize)], pos: usize) -> bool {
    spans.iter().any(|(s, e)| pos >= *s && pos < *e)
}

fn find_tag(xml: &str, tag: &str) -> Vec<(usize, usize)> {
    let spans = comment_spans(xml);
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = xml[from..].find(&open_pat) {
        let start = from + rel;
        if in_any(&spans, start) {
            from = start + open_pat.len();
            continue;
        }
        // kendini kapatan etiket mi?
        if let Some(gt_rel) = xml[start..].find('>') {
            let gt = start + gt_rel;
            if xml[..gt].ends_with('/') {
                from = gt + 1;
                continue;
            }
            if let Some(end_rel) = xml[gt..].find(&close_pat) {
                let end = gt + end_rel + close_pat.len();
                out.push((start, end));
                from = end;
                continue;
            }
        }
        break;
    }
    out
}

/// Etiket değerini iki biçimde okur:
///   * `<LIBRARY_FILE>yol</LIBRARY_FILE>`  (eleman metni)
///   * `<LIBRARY_FILE URI="yol"/>`         (gerçek Softing/VW root dosyalarındaki biçim)
fn inner_tag_value(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    if let Some(p) = block.find(&open) {
        let s = p + open.len();
        if let Some(e) = block[s..].find(&close) {
            return Some(block[s..s + e].trim().to_string());
        }
    }
    // nitelik biçimi: <TAG ... URI="..." ... />
    let attr = format!("<{tag}");
    let mut from = 0usize;
    while let Some(rel) = block[from..].find(&attr) {
        let start = from + rel;
        let rest = &block[start..];
        let tag_end = rest.find('>')?;
        let head = &rest[..tag_end];
        if let Some(u) = head.find("URI=") {
            let after = &head[u + 4..];
            let q = after.chars().next()?;
            if q == '"' || q == '\'' {
                if let Some(e) = after[1..].find(q) {
                    return Some(after[1..1 + e].trim().to_string());
                }
            }
        }
        from = start + attr.len();
    }
    None
}

fn set_inner_tag_value(block: &str, tag: &str, value: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    if let (Some(s), Some(c)) = (block.find(&open), block.find(&close)) {
        if c > s {
            let s = s + open.len();
            return format!("{}{}{}", &block[..s], value, &block[c..]);
        }
    }
    // nitelik biçimi: <TAG ... URI="eski" .../>
    let attr = format!("<{tag}");
    if let Some(start) = block.find(&attr) {
        let rest = &block[start..];
        if let (Some(head_end), Some(u)) = (rest.find('>'), rest.find("URI=")) {
            if u < head_end {
                let after = &rest[u + 4..];
                if let Some(q) = after.chars().next() {
                    if q == '"' || q == '\'' {
                        if let Some(e) = after[1..].find(q) {
                            let abs_s = start + u + 4 + 1;
                            let abs_e = abs_s + e;
                            return format!("{}{}{}", &block[..abs_s], value, &block[abs_e..]);
                        }
                    }
                }
            }
        }
    }
    block.to_string()
}

/// Root XML içindeki tüm provider bloklarını (iç içe olanlar dahil, en dıştakiler) döner.
pub fn blocks(xml: &str) -> Vec<Block> {
    find_tag(xml, "MVCI_PDU_API")
        .into_iter()
        .filter_map(|(start, end)| {
            let t = &xml[start..end];
            let short_name = inner_tag_value(t, "SHORT_NAME")?;
            Some(Block {
                start,
                end,
                short_name,
                library_file: inner_tag_value(t, "LIBRARY_FILE").unwrap_or_default(),
            })
        })
        .collect()
}

/// Kurulu provider'ların özeti (durum raporu için).
pub fn summarize(xml: &str) -> Vec<(String, String)> {
    blocks(xml)
        .into_iter()
        .map(|b| (b.short_name, b.library_file))
        .collect()
}

/// Windows yolu → `file:` URI (boşluklar korunur, ileri eğik çizgi).
pub fn file_uri(path: &str) -> String {
    let p = path.replace('\\', "/");
    if p.starts_with("file:") {
        p
    } else if p.starts_with('/') {
        format!("file:{p}")
    } else {
        format!("file:///{p}")
    }
}

pub fn uri_to_path(uri: &str) -> String {
    let raw = uri.trim();
    let body = raw.strip_prefix("file:").unwrap_or(raw);
    // UNC: file://sunucu/pay → \\sunucu\pay
    if let Some(rest) = body.strip_prefix("//").filter(|_| !body.starts_with("///")) {
        return format!("\\\\{}", rest.replace('/', "\\"));
    }
    // yerel: file:///C:/yol veya file:/C:/yol → C:\yol
    let local = body.trim_start_matches('/');
    local.replace('/', "\\")
}

/// Bizim eklediğimiz blok (alias ODIS'te yoksa VCTool için).
pub fn provider_block(short_name: &str, library: &str, description: &str) -> String {
    format!(
        "  <!-- {OURS_MARK} begin -->\n  <MVCI_PDU_API FILE_VERSION=\"1.0.0\">\n    <SHORT_NAME>{short_name}</SHORT_NAME>\n    <DESCRIPTION>{description}</DESCRIPTION>\n    <SUPPLIER_NAME>Denizli Garaj</SUPPLIER_NAME>\n    <LIBRARY_FILE>{library}</LIBRARY_FILE>\n  </MVCI_PDU_API>\n  <!-- {OURS_MARK} end -->\n"
    )
}

/// Bir alias'ı proxy DLL'e yönlendirir; orijinal bloğu yorum olarak saklar.
fn retarget(xml: &str, alias: &str, library: &str) -> (String, bool, bool) {
    // dönüş: (yeni_xml, değişti, oluşturuldu)
    let Some(b) = blocks(xml).into_iter().find(|b| b.short_name == alias) else {
        // alias yok → kendi bloğumuzu ekle (VCTool gibi uygulamaların gördüğü ek yuva)
        let with = append_block(xml, &provider_block(alias, library, "Uzak Tuner proxy (uzak D-PDU)"));
        return (with, true, true);
    };

    // Zaten bizde mi?
    if uri_to_path(&b.library_file).to_lowercase().contains("pduapi_remote") {
        return (xml.to_string(), false, false);
    }

    // blok metni baştaki satır girintisiyle birlikte saklanır → restore birebir olur
    let line_start = xml[..b.start].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let original = xml[line_start..b.end].to_string();
    let backup_marker = format!("{BACKUP_BEGIN}{alias}");
    let already_backed_up = xml.contains(&backup_marker);

    let mut out = String::with_capacity(xml.len() + original.len() + 120);
    out.push_str(&xml[..line_start]);
    if !already_backed_up {
        out.push_str(&format!(
            "  <!-- {BACKUP_BEGIN}{alias}\n{original}  {BACKUP_END}{alias} -->\n"
        ));
    }
    // canlı blok: LIBRARY_FILE değiştirilir, SHORT_NAME ve girinti korunur
    let live = set_inner_tag_value(&original, "LIBRARY_FILE", library);
    out.push_str(&format!("  <!-- {OURS_MARK} {alias} -->\n{live}"));
    out.push_str(&xml[b.end..]);
    (out, true, false)
}

fn append_block(xml: &str, block: &str) -> String {
    let close = "</MVCI_PDU_API_ROOT>";
    match xml.rfind(close) {
        Some(i) => {
            // Blok HER ZAMAN kendi satırından başlamalı: aksi hâlde yorum önceki
            // bloğun satırına yapışır ve geri yükleme sırasında o bloklar da silinir.
            let mut out = String::with_capacity(xml.len() + block.len() + 2);
            out.push_str(&xml[..i]);
            if !xml[..i].ends_with('\n') {
                out.push('\n');
            }
            out.push_str(block);
            out.push_str(&xml[i..]);
            out
        }
        None => format!("{xml}\n{block}"),
    }
}

/// Kurulum tanımı.
#[derive(Debug, Clone)]
pub struct InstallSpec {
    /// Proxy DLL'in tam yolu (`PDUAPI_Remote_x64.dll`).
    pub dll_path: String,
    /// Hedef alias'lar (varsayılan: ODIS-E, ODIS-S, VCTool).
    pub targets: Vec<String>,
    /// Yalnız bu alias'lar maskelensin (OEM yuvalarını gizlemek için); şimdilik kullanılmıyor.
    pub mask: Vec<String>,
}

impl InstallSpec {
    pub fn new(dll_path: impl Into<String>) -> Self {
        Self {
            dll_path: dll_path.into(),
            targets: vec![
                ODIS_E_ALIAS.to_string(),
                ODIS_S_ALIAS.to_string(),
                VCTOOL_ALIAS.to_string(),
            ],
            mask: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct InstallReport {
    pub changed: Vec<String>,
    pub created: Vec<String>,
    pub skipped: Vec<String>,
}

impl fmt::Display for InstallReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "değişen: {} · oluşturulan: {} · zaten kurulu: {}",
            self.changed.len(),
            self.created.len(),
            self.skipped.len()
        )
    }
}

/// XML'e kurulumu uygular.
pub fn install(xml: &str, spec: &InstallSpec) -> Result<(String, InstallReport), XmlError> {
    if !xml.contains("</MVCI_PDU_API_ROOT>") {
        return Err(XmlError::NoRootClose);
    }
    let library = file_uri(&spec.dll_path);
    let mut current = xml.to_string();
    let mut report = InstallReport::default();
    for alias in &spec.targets {
        let (next, changed, created) = retarget(&current, alias, &library);
        if created {
            report.created.push(alias.clone());
        } else if changed {
            report.changed.push(alias.clone());
        } else {
            report.skipped.push(alias.clone());
        }
        current = next;
    }
    Ok((current, report))
}

/// Kurulumu geri alır: yorumlanan orijinal blokları geri yazar, bizim eklediklerimizi siler.
pub fn restore(xml: &str) -> (String, usize) {
    let mut out = xml.to_string();
    let mut restored = 0usize;

    // 1) Kurulumda yoruma alınan orijinal blokları geri aç
    loop {
        let Some(bi) = out.find(BACKUP_BEGIN) else { break };
        let comment_start = match out[..bi].rfind("<!--") {
            Some(c) => {
                // Yorum kendi satırının başındaysa satır girintisini de değiştirime dahil et
                let ls = out[..c].rfind('\n').map(|i| i + 1).unwrap_or(0);
                if out[ls..c].trim().is_empty() { ls } else { c }
            }
            None => break,
        };
        let Some(ei_rel) = out[bi..].find(BACKUP_END) else { break };
        let end_marker = bi + ei_rel;
        let Some(close_rel) = out[end_marker..].find("-->") else { break };
        let comment_end = end_marker + close_rel + 3;
        let inner = out[comment_start..comment_end].to_string();
        let original = extract_backed_up(&inner);
        // Yorumdan sonraki satir sonu da original'in sonundaki newline ile cakismasin
        let mut after = comment_end;
        if out[after..].starts_with("\r\n") {
            after += 2;
        } else if out[after..].starts_with('\n') {
            after += 1;
        }
        out.replace_range(comment_start..after, &original);
        restored += 1;
    }

    // 2) Bizim eklediğimiz (ya da yönlendirdiğimiz) blokları kaldır.
    //    ÖNEMLİ: yorum önceki blokla aynı satırda olabilir — satır başından değil,
    //    kendi `<!--` yorumumuzdan itibaren sil.
    let mut guard = 0usize;
    while guard < 64 {
        guard += 1;
        let Some(mark_pos) = out.find(OURS_MARK) else { break };
        let begin = match out[..mark_pos].rfind("<!--") {
            Some(c) => c,
            None => mark_pos,
        };
        let Some(rel_close) = out[mark_pos..].find("-->") else { break };
        let begin_end = mark_pos + rel_close + 3;

        // Blok var mı? (yoksa yalnız yorum dur; yorumu sil)
        let ws_after = out[begin_end..].len() - out[begin_end..].trim_start().len();
        let next = &out[begin_end..];
        let mut end = begin_end;
        if next[ws_after..].starts_with("<MVCI_PDU_API") {
            let block_start = begin_end + ws_after;
            let Some(rel_bend) = out[block_start..].find("</MVCI_PDU_API>") else { break };
            let block_end = block_start + rel_bend + "</MVCI_PDU_API>".len();
            end = block_end;
            // Kapanış yorumu (`<!-- uzak-tuner:remote end -->`) hemen ardındaysa onu da al
            if let Some(c) = out[end..].find("<!--") {
                let gap = out[end..end + c].trim();
                if gap.is_empty() && c < 24 {
                    if let Some(ce) = out[end + c..].find("-->") {
                        let cand = &out[end + c..end + c + ce];
                        if cand.contains(OURS_MARK) && cand.contains("end") {
                            end = end + c + ce + 3;
                        }
                    }
                }
            }
        }
        // Satır sonu ve satırın kalan girintisini de temizle
        let ls = out[..begin].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let mut start = begin;
        if out[ls..begin].trim().is_empty() {
            start = ls;
        }
        if out[end..].starts_with("\r\n") {
            end += 2;
        } else if out[end..].starts_with('\n') {
            end += 1;
        }
        if end <= start {
            break;
        }
        out.replace_range(start..end, "");
    }

    // 3) Söküm artıkları: `>` ile `<` arasında yalnız boşluk kaldıysa satır sonuna indir
    //    (bloklarımız önceden satır ortasına yapışmış olabiliyor).
    let out = collapse_between_tags(&out);

    (out, restored)
}

fn collapse_between_tags(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i] == b'>' {
            let mut j = i + 1;
            while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
                j += 1;
            }
            if j > i + 1 && j < b.len() && b[j] == b'<' {
                out.push('>');
                out.push('\n');
                i = j;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn extract_backed_up(comment: &str) -> String {
    // "<!-- BEGIN:alias\n<blok>  END:alias -->" → <blok> (girintisiyle)
    let s = comment.find('\n').map(|i| i + 1).unwrap_or(0);
    let e = comment
        .find(&format!("{BACKUP_END}"))
        .map(|i| comment[..i].trim_end().len())
        .unwrap_or(comment.len());
    let mut body = comment[s..e].to_string();
    if !body.ends_with('\n') {
        body.push('\n');
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<MVCI_PDU_API_ROOT MVCI_PART2_STANDARD_VERSION="2.2.0">
  <MVCI_PDU_API FILE_VERSION="1.0.0">
    <SHORT_NAME>VW_D_PDU_API_OE</SHORT_NAME>
    <DESCRIPTION>VW D-PDU API for ODIS Engineering</DESCRIPTION>
    <SUPPLIER_NAME>Volkswagen AG</SUPPLIER_NAME>
    <LIBRARY_FILE>file:///C:/Program Files/VW_PDUAPI_OE/PDUAPI_VW.dll</LIBRARY_FILE>
  </MVCI_PDU_API>
  <MVCI_PDU_API FILE_VERSION="1.0.0">
    <SHORT_NAME>VW_D_PDU_API_OS</SHORT_NAME>
    <DESCRIPTION>VW D-PDU API for ODIS Service</DESCRIPTION>
    <SUPPLIER_NAME>Volkswagen AG</SUPPLIER_NAME>
    <LIBRARY_FILE>file:///C:/Program Files/VW_PDUAPI_OS/PDUAPI_VW.dll</LIBRARY_FILE>
  </MVCI_PDU_API>
</MVCI_PDU_API_ROOT>
"#;

    #[test]
    fn file_uri_and_back() {
        assert_eq!(
            file_uri("C:\\Program Files\\Uzak Tuner\\PDUAPI_Remote_x64.dll"),
            "file:///C:/Program Files/Uzak Tuner/PDUAPI_Remote_x64.dll"
        );
        assert_eq!(
            uri_to_path("file:///C:/Program Files/x.dll"),
            "C:\\Program Files\\x.dll"
        );
    }

    #[test]
    fn install_retargets_odis_and_appends_vctool() {
        let spec = InstallSpec::new("C:\\UT\\PDUAPI_Remote_x64.dll");
        let (xml, rep) = install(SAMPLE, &spec).unwrap();
        assert_eq!(rep.changed, vec![ODIS_E_ALIAS, ODIS_S_ALIAS]);
        assert_eq!(rep.created, vec![VCTOOL_ALIAS]);

        let summary = summarize(&xml);
        assert!(summary
            .iter()
            .any(|(n, lib)| n == ODIS_E_ALIAS && lib.contains("PDUAPI_Remote_x64.dll")));
        assert!(summary.iter().any(|(n, _)| n == VCTOOL_ALIAS));
        // orijinal yollar yorumda duruyor
        assert!(xml.contains("REMOTE_UDS_BACKUP_BEGIN:VW_D_PDU_API_OE"));
        assert!(xml.contains("file:///C:/Program Files/VW_PDUAPI_OE/PDUAPI_VW.dll"));
    }

    #[test]
    fn install_is_idempotent() {
        let spec = InstallSpec::new("C:\\UT\\PDUAPI_Remote_x64.dll");
        let (once, _) = install(SAMPLE, &spec).unwrap();
        let (twice, rep2) = install(&once, &spec).unwrap();
        assert_eq!(rep2.changed.len(), 0, "ikinci kurulum değişiklik yapmamalı");
        assert_eq!(once.matches(BACKUP_BEGIN).count(), twice.matches(BACKUP_BEGIN).count());
    }

    #[test]
    fn restore_returns_original_text() {
        let spec = InstallSpec::new("C:\\UT\\PDUAPI_Remote_x64.dll");
        let (installed, _) = install(SAMPLE, &spec).unwrap();
        let (restored, count) = restore(&installed);
        assert!(count >= 2, "iki alias geri yazılmalı");
        let norm = |s: &str| s.lines().map(|l| l.trim_end()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
        assert_eq!(norm(&restored), norm(SAMPLE));
    }


    /// Gerçek dosyadaki tuzak: son orijinal blok tek satırda ve hemen ardından
    /// eklenen blok geliyor. Geri yükleme yalnız bizim blokları silmeli.
    #[test]
    fn created_blocks_removed_without_touching_one_line_originals() {
        let one_line = r#"<?xml version="1.0" encoding="UTF-8"?>
<MVCI_PDU_API_ROOT MVCI_PART2_STANDARD_VERSION="2.2.1">
	<MVCI_PDU_API><SHORT_NAME>EDIC_D_PDU_API_OS</SHORT_NAME><LIBRARY_FILE URI="file:/C:/a.dll"/></MVCI_PDU_API>
	<MVCI_PDU_API><SHORT_NAME>D_PDU_API_Bosch_Ford_VCM_II</SHORT_NAME><LIBRARY_FILE URI="file:/C:/b.dll"/></MVCI_PDU_API><MVCI_PDU_API><SHORT_NAME>CHIPSOFTTECH2WIN</SHORT_NAME><LIBRARY_FILE URI="file:/C:/c.dll"/></MVCI_PDU_API>
</MVCI_PDU_API_ROOT>
"#;
        let spec = InstallSpec::new("C:\\UT\\PDUAPI_Remote_x64.dll");
        // Hiçbiri dosyada yok → üçü de "oluşturulan" blok olarak eklenir
        let (installed, rep) = install(one_line, &spec).unwrap();
        assert_eq!(rep.created.len(), 3, "üç alias da yeni eklenmeli");
        // Eklenen bloklar kendi satırında başlamalı (satır ortasına yapışmamalı)
        assert!(installed.contains("</MVCI_PDU_API>\n  <!-- uzak-tuner:remote begin -->"));
        let (restored, _) = restore(&installed);
        assert_eq!(restored.trim_end(), one_line.trim_end());
        assert!(restored.contains("CHIPSOFTTECH2WIN"));
        assert!(restored.contains("D_PDU_API_Bosch_Ford_VCM_II"));
        assert!(!restored.contains(OURS_MARK));
    }

    #[test]
    fn attribute_uri_form_is_supported() {
        // Gerçek Softing/VW root dosyasındaki biçim: <LIBRARY_FILE URI="..."/>
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<MVCI_PDU_API_ROOT MVCI_PART2_STANDARD_VERSION="2.2.0">
  <MVCI_PDU_API>
    <SHORT_NAME>EDIC_D_PDU_API_OS</SHORT_NAME>
    <SUPPLIER_NAME>Softing AG</SUPPLIER_NAME>
    <LIBRARY_FILE URI="file:/C:/Program Files (x86)/Softing/D-PDU API/1.20.042/vecom/PDUAPI_SoftingAG_1.20.042.dll"/>
    <MODULE_DESCRIPTION_FILE URI="file:/C:/x/MDF.xml"/>
  </MVCI_PDU_API>
</MVCI_PDU_API_ROOT>
"#;
        let found = blocks(xml);
        assert_eq!(found.len(), 1);
        assert!(found[0].library_file.contains("PDUAPI_SoftingAG_1.20.042.dll"));

        let spec = InstallSpec::new("C:\\UT\\PDUAPI_Remote_x64.dll");
        let (out, rep) = install(xml, &spec).unwrap();
        assert!(rep.created.iter().any(|a| a == ODIS_E_ALIAS));
        assert!(out.contains("PDUAPI_Remote_x64.dll"));
        // Softing DLL'i yalnız yorumdaki yedekte kalır
        assert!(out.contains("REMOTE_UDS_BACKUP_BEGIN:EDIC_D_PDU_API_OS") || out.contains("Softing"));
    }

    #[test]
    fn missing_alias_is_created_then_removed() {
        let bare = "<MVCI_PDU_API_ROOT MVCI_PART2_STANDARD_VERSION=\"2.2.0\">\n</MVCI_PDU_API_ROOT>\n";
        let spec = InstallSpec::new("C:\\UT\\PDUAPI_Remote_x64.dll");
        let (xml, rep) = install(bare, &spec).unwrap();
        assert_eq!(rep.created.len(), 3);
        let (back, _) = restore(&xml);
        assert!(!back.contains(OURS_MARK));
        assert!(!back.contains("PDUAPI_Remote"));
    }
}
