//! Operatör + Ajan arayüzü (egui/eframe). `--features gui` ile derlenir.
//!
//! Oturum mantığı CLI ile **aynı** fonksiyonlardır (`operator_session` / `agent_session`);
//! GUI yalnız olayları dinleyip çizer. Böylece iki yüzey arasında davranış farkı oluşmaz.

use crate::{agent_session, operator_session, EventSink, OperatorEvent, Opts};
use eframe::egui;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use ut_protocol::AgentCaps;

// ---------------------------------------------------------------------------
// Tema
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Theme {
    System,
    Light,
    Dark,
}

impl Theme {
    fn label(self) -> &'static str {
        match self {
            Theme::System => "Sistem",
            Theme::Light => "Açık",
            Theme::Dark => "Koyu",
        }
    }

    /// true = koyu
    fn resolve(self) -> bool {
        match self {
            Theme::Light => false,
            Theme::Dark => true,
            Theme::System => windows_prefers_dark(),
        }
    }
}

/// Windows "uygulama modu" ayarını okur (varsayılan: koyu).
fn windows_prefers_dark() -> bool {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        if let Ok(key) = winreg::RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        {
            if let Ok(light) = key.get_value::<u32, _>("AppsUseLightTheme") {
                return light == 0;
            }
        }
        true
    }
    #[cfg(not(windows))]
    {
        true
    }
}

// ---------------------------------------------------------------------------
// Oturum koruması
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn sleep_guard(enable: bool) -> bool {
    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    let flags = if enable {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe { SetThreadExecutionState(flags) != 0 }
}

#[cfg(not(windows))]
fn sleep_guard(_enable: bool) -> bool {
    false
}

/// Windows Update'i N gün duraklatır (yönetici gerekir; başarısızsa dürüst hata).
fn pause_windows_update(days: u64) -> Result<(), String> {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE};
        let key = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(
                "SOFTWARE\\Microsoft\\WindowsUpdate\\UX\\Settings",
                KEY_SET_VALUE | KEY_READ,
            )
            .map_err(|e| format!("kayıt defteri açılamadı (yönetici gerekir): {e}"))?;
        let start = iso_now(0);
        let end = iso_now(days);
        for (name, value) in [
            ("PauseFeatureUpdatesStartTime", &start),
            ("PauseFeatureUpdatesEndTime", &end),
            ("PauseQualityUpdatesStartTime", &start),
            ("PauseQualityUpdatesEndTime", &end),
        ] {
            key.set_value(name, value)
                .map_err(|e| format!("{name} yazılamadı: {e}"))?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = days;
        Err("yalnız Windows".into())
    }
}

/// chrono olmadan tarih: Hinnant algoritması.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn iso_now(add_days: u64) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        + add_days as i64 * 86_400;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

// ---------------------------------------------------------------------------
// Yardımcılar
// ---------------------------------------------------------------------------

/// Uzun kimliği grup sınırında satırlara böler (pikselde ortadan bölünmesin).
fn grouped_lines(code: &str, per_line: usize) -> Vec<String> {
    code.split('-')
        .collect::<Vec<_>>()
        .chunks(per_line)
        .map(|c| c.join("-"))
        .collect()
}

fn stamp() -> String {
    let s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        % 86_400;
    format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Operator,
    Agent,
}

struct Ui {
    role: Role,
    base_relay: String,
    rx: Option<Receiver<OperatorEvent>>,
    code: String,
    recovery: String,
    input: String,
    caps: Option<AgentCaps>,
    state: String,
    listeners: Vec<String>,
    logs: Vec<String>,
    rtts: Vec<f64>,
    theme: Theme,
    applied_dark: Option<bool>,
    copied_at: Option<std::time::Instant>,
    protect_sleep: bool,
    protect_wu: bool,
    running: bool,
}

impl Ui {
    fn new(role: Role, relay: String) -> Self {
        Self {
            role,
            base_relay: relay,
            rx: None,
            code: String::new(),
            recovery: String::new(),
            input: String::new(),
            caps: None,
            state: match role {
                Role::Operator => "lobi açılıyor…".into(),
                Role::Agent => "teknisyen kodunu yapıştır".into(),
            },
            listeners: Vec::new(),
            logs: Vec::new(),
            rtts: Vec::new(),
            theme: Theme::System,
            applied_dark: None,
            copied_at: None,
            protect_sleep: true,
            protect_wu: false,
            running: false,
        }
    }

    fn log(&mut self, s: impl Into<String>) {
        self.logs.push(format!("{}  {}", stamp(), s.into()));
        if self.logs.len() > 300 {
            self.logs.remove(0);
        }
    }

    fn pump(&mut self) {
        let Some(rx) = self.rx.as_ref() else { return };
        let mut batch = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            batch.push(ev);
        }
        for ev in batch {
            match ev {
                OperatorEvent::Code { code, recovery } => {
                    // Uçbirimden başlatıldıysa kod stdout'a da düşsün (betik/otel entegrasyonu).
                    println!("PAIRING CODE: {code}");
                    println!("KURTARMA: {recovery}");
                    self.code = code;
                    self.recovery = recovery;
                    self.state = "kod hazır · karşı taraf bekleniyor".into();
                    self.log("eşleşme kodu üretildi");
                }
                OperatorEvent::State(s) => {
                    self.state = s.clone();
                    self.log(s);
                }
                OperatorEvent::Log(s) => self.log(s),
                OperatorEvent::Listener(s) => {
                    self.listeners.push(s.clone());
                    self.log(s);
                }
                OperatorEvent::Rtt(ms) => {
                    self.rtts.push(ms);
                    if self.rtts.len() > 40 {
                        self.rtts.remove(0);
                    }
                }
                OperatorEvent::Caps(c) => {
                    self.state = "kimlik doğrulandı · envanter alındı".into();
                    self.caps = Some(c);
                }
            }
        }
    }

    fn spawn_session(&mut self, opts: Opts, role: Role) {
        let (tx, rx) = channel::<OperatorEvent>();
        let sink: EventSink = Arc::new(move |e: OperatorEvent| {
            let _ = tx.send(e);
        });
        self.rx = Some(rx);
        self.running = true;
        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(e) => {
                    eprintln!("runtime: {e}");
                    return;
                }
            };
            rt.block_on(async move {
                let r = match role {
                    Role::Operator => operator_session(opts, None, sink).await.map(|_| ()),
                    Role::Agent => agent_session(opts, sink).await.map(|_| ()),
                };
                if let Err(e) = r {
                    eprintln!("oturum kapandı: {e}");
                }
            });
        });
    }
}

impl eframe::App for Ui {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dark = self.theme.resolve();
        if self.applied_dark != Some(dark) {
            ctx.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            self.applied_dark = Some(dark);
        }
        if matches!(self.theme, Theme::System) {
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        self.pump();

        egui::TopBottomPanel::top("bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let color = if self.caps.is_some() || !self.rtts.is_empty() {
                    egui::Color32::from_rgb(61, 200, 120)
                } else {
                    egui::Color32::from_gray(140)
                };
                ui.colored_label(color, "●");
                ui.strong(match self.role {
                    Role::Operator => "Uzak Tuner · Operator",
                    Role::Agent => "Uzak Tuner · Agent",
                });
                ui.separator();
                ui.label(egui::RichText::new(&self.state).small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    egui::ComboBox::from_id_salt("theme")
                        .selected_text(self.theme.label())
                        .show_ui(ui, |ui| {
                            for t in [Theme::System, Theme::Light, Theme::Dark] {
                                ui.selectable_value(&mut self.theme, t, t.label());
                            }
                        });
                    ui.label(egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).small());
                });
            });
        });

        egui::TopBottomPanel::bottom("log")
            .resizable(true)
            .default_height(150.0)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new("OTURUM GÜNLÜĞÜ").small().weak());
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &self.logs {
                            ui.label(egui::RichText::new(line).monospace().size(11.0));
                        }
                    });
            });

        egui::CentralPanel::default().show(ctx, |ui| match self.role {
            Role::Operator => self.draw_operator(ui),
            Role::Agent => self.draw_agent(ui),
        });
    }
}

impl Ui {
    fn draw_operator(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("EŞLEŞME KODU").small().weak());
        if self.code.is_empty() {
            ui.label(egui::RichText::new("…").size(22.0));
        } else {
            for line in grouped_lines(&self.code, 5) {
                ui.label(egui::RichText::new(line).monospace().size(21.0));
            }
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.code.is_empty(),
                    egui::Button::new("Kodu kopyala").min_size(egui::vec2(140.0, 30.0)),
                )
                .clicked()
            {
                ui.ctx().copy_text(self.code.clone());
                self.copied_at = Some(std::time::Instant::now());
            }
            if let Some(t) = self.copied_at {
                if t.elapsed().as_secs() < 3 {
                    ui.colored_label(egui::Color32::from_rgb(61, 200, 120), "kopyalandı");
                }
            }
            if ui
                .add_enabled(!self.recovery.is_empty(), egui::Button::new("Kurtarma kopyala"))
                .clicked()
            {
                ui.ctx().copy_text(self.recovery.clone());
                self.log("kurtarma bilgisi kopyalandı");
            }
        });

        ui.add_space(6.0);
        ui.separator();

        let last = self.rtts.last().copied().unwrap_or(0.0);
        let avg = if self.rtts.is_empty() {
            0.0
        } else {
            self.rtts.iter().sum::<f64>() / self.rtts.len() as f64
        };
        ui.horizontal(|ui| {
            ui.label(format!("RTT {last:.1} ms"));
            ui.separator();
            ui.label(format!("ort {avg:.1} ms"));
            ui.separator();
            ui.label(format!("ölçüm {}", self.rtts.len()));
        });
        self.draw_bars(ui);

        ui.add_space(6.0);
        ui.separator();
        ui.label(egui::RichText::new("ADAPTÖR MODU").small().weak());

        let caps = self.caps.clone();
        // Sağlayıcı **varsa** D-PDU kullanılabilir: bitlik uymuyorsa ajan x86 helper ile yükler.
        let dpdu_ok = caps
            .as_ref()
            .map(|c| !c.pdu.is_empty())
            .unwrap_or(false);
        let j2534_ok = caps.as_ref().map(|c| !c.j2534.is_empty()).unwrap_or(false);
        let doip_ok = caps.as_ref().map(|c| c.doip_target.is_some()).unwrap_or(false);

        let pending = caps.is_none();
        for (label, ok, why) in [
            (
                "D-PDU (Native) · VAS5054A / VAS6154A",
                dpdu_ok,
                if pending { "ajan bağlanınca belirlenir" } else { "sağlayıcı yok" },
            ),
            (
                "D-PDU (VAS6154A compat) · VCDS / VCTool",
                dpdu_ok,
                if pending { "ajan bağlanınca belirlenir" } else { "sağlayıcı yok" },
            ),
            (
                "Direct DoIP (TCP 13400)",
                doip_ok,
                if pending { "ajan bağlanınca belirlenir" } else { "ajan --doip-target vermedi" },
            ),
            (
                "J2534 PassThru 04.04",
                j2534_ok,
                if pending { "ajan bağlanınca belirlenir" } else { "kayıtlı PassThru yok" },
            ),
        ] {
            ui.horizontal(|ui| {
                let mut on = ok;
                if ui
                    .add_enabled(ok, egui::Checkbox::new(&mut on, label))
                    .clicked()
                {
                    self.log(format!("mod seçildi: {label}"));
                }
                if !ok {
                    ui.label(egui::RichText::new(why).small().weak());
                }
            });
        }

        if let Some(c) = &self.caps {
            ui.add_space(6.0);
            ui.separator();
            ui.label(egui::RichText::new("ARAÇ TARAFI").small().weak());
            ui.label(
                egui::RichText::new(format!("{} · {}", c.os, c.bitness))
                    .small()
                    .weak(),
            );
            for p in &c.pdu {
                ui.horizontal(|ui| {
                    ui.label(if p.loadable { "●" } else { "○" });
                    ui.label(&p.name);
                    ui.label(egui::RichText::new(&p.bitness).small().weak());
                    if !p.loadable {
                        ui.label(egui::RichText::new("helper gerekir").small().weak());
                    }
                });
            }
            if !c.j2534.is_empty() {
                ui.label(egui::RichText::new(format!("J2534: {}", c.j2534.join(", "))).small());
            }
        }
    }

    fn draw_bars(&self, ui: &mut egui::Ui) {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::hover());
        if self.rtts.is_empty() {
            ui.painter().text(
                rect.left_center(),
                egui::Align2::LEFT_CENTER,
                "henüz ölçüm yok",
                egui::FontId::proportional(11.0),
                ui.visuals().weak_text_color(),
            );
            return;
        }
        let max = self.rtts.iter().cloned().fold(0.0_f64, f64::max).max(1.0);
        let n = self.rtts.len();
        let w = rect.width() / n as f32;
        let accent = ui.visuals().selection.bg_fill;
        for (i, v) in self.rtts.iter().enumerate() {
            let h = (*v / max) as f32 * rect.height();
            let x = rect.left() + i as f32 * w;
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(x, rect.bottom() - h),
                    egui::pos2(x + (w * 0.7).max(1.0), rect.bottom()),
                ),
                1.0,
                accent,
            );
        }
    }

    fn draw_agent(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("TEKNİSYEN KODU").small().weak());
        ui.add(
            egui::TextEdit::singleline(&mut self.input)
                .hint_text("ZZZZZ-QQ7KP-…")
                .desired_width(f32::INFINITY)
                .font(egui::TextStyle::Monospace),
        );

        let mut connect = false;
        ui.horizontal(|ui| {
            let can = !self.input.trim().is_empty() && !self.running;
            if ui
                .add_enabled(can, egui::Button::new("Bağlan").min_size(egui::vec2(120.0, 30.0)))
                .clicked()
            {
                connect = true;
            }
            if ui.button("Yapıştır").clicked() {
                let pasted = ui.ctx().input(|i| {
                    i.events.iter().find_map(|e| match e {
                        egui::Event::Paste(t) => Some(t.clone()),
                        _ => None,
                    })
                });
                if let Some(text) = pasted {
                    self.input = text.trim().to_string();
                }
            }
            if self.running {
                ui.label(egui::RichText::new("oturum açık").small().weak());
            }
        });

        if connect {
            let mut opts = Opts::empty();
            opts.relay = self.base_relay.clone();
            opts.code = Some(self.input.trim().to_string());
            self.log("bağlanılıyor…");
            if self.protect_sleep {
                let ok = sleep_guard(true);
                self.log(if ok {
                    "uyku engellendi"
                } else {
                    "uyku engellenemedi"
                });
            }
            self.spawn_session(opts, Role::Agent);
        }

        ui.add_space(6.0);
        ui.separator();
        ui.label(egui::RichText::new("ARACINDAKİ ADAPTÖR").small().weak());
        match &self.caps {
            None => {
                ui.label(
                    egui::RichText::new("bağlanınca otomatik algılanır")
                        .small()
                        .weak(),
                );
            }
            Some(c) => {
                for p in &c.pdu {
                    ui.horizontal(|ui| {
                        ui.label(if p.loadable { "●" } else { "○" });
                        ui.label(&p.name);
                        ui.label(egui::RichText::new(&p.bitness).small().weak());
                    });
                }
                if !c.j2534.is_empty() {
                    ui.label(format!("J2534: {}", c.j2534.join(", ")));
                }
                if c.pdu.is_empty() && c.j2534.is_empty() {
                    ui.colored_label(
                        egui::Color32::from_rgb(220, 160, 60),
                        "adaptör/sürücü bulunamadı — OBD adaptörünü takın",
                    );
                }
            }
        }

        ui.add_space(6.0);
        ui.separator();
        ui.label(egui::RichText::new("OTURUM KORUMASI").small().weak());
        ui.checkbox(&mut self.protect_sleep, "Uykuyu engelle (oturum boyunca)");
        let wu = ui.checkbox(&mut self.protect_wu, "Windows Update'i 7 gün duraklat");
        if wu.changed() && self.protect_wu {
            match pause_windows_update(7) {
                Ok(()) => self.log("Windows Update 7 gün duraklatıldı"),
                Err(e) => {
                    self.protect_wu = false;
                    self.log(format!("Update duraklatılamadı: {e}"));
                }
            }
        }
    }
}

fn run_ui(title: &str, mut ui: Ui) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([940.0, 700.0])
            .with_min_inner_size([760.0, 540.0])
            .with_title(title),
        ..Default::default()
    };
    let dark = ui.theme.resolve();
    eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            Ok(Box::new(ui))
        }),
    )
    .map_err(|e| anyhow::anyhow!("pencere açılamadı: {e}"))
}

/// Operatör penceresi: lobi açar, kod üretir, karşı tarafın envanterini gösterir.
pub fn run_operator(opts: Opts) -> anyhow::Result<()> {
    let mut ui = Ui::new(Role::Operator, opts.relay.clone());
    // GUI her zaman yerel köprüyü açar: ODIS/VCTool bu soketten bağlanır ve
    // oturum `local_serve` üzerinden yürür (kalp atışı, envanter, istekler).
    let mut o = opts;
    o.pings = 0;
    if o.dpdu_listen.is_none() && o.doip_listen.is_none() {
        o.dpdu_listen = Some("127.0.0.1:27900".to_string());
    }
    ui.spawn_session(o, Role::Operator);
    run_ui("Uzak Tuner · Operator", ui)
}

/// Ajan penceresi: kod yapıştırılınca bağlanır.
pub fn run_agent(opts: Opts) -> anyhow::Result<()> {
    let mut ui = Ui::new(Role::Agent, opts.relay.clone());
    if let Some(code) = opts.code.clone() {
        ui.input = code;
        // Kod hazır geldiyse (kısayol/komut satırı) elle tıklama bekleme.
        let mut o = opts;
        o.gui = false;
        ui.log("bağlanılıyor (kod hazır)…");
        ui.spawn_session(o, Role::Agent);
    }
    run_ui("Uzak Tuner · Agent", ui)
}
