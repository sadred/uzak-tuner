//! Operatör + Ajan arayüzü (egui / eframe 0.31) — "kartlı koyu" modern düzen.
//!
//! Oturum mantığı CLI ile **aynı** fonksiyonlardır (`operator_session` / `agent_session`);
//! GUI yalnız olayları dinleyip çizer. Tasarım: koyu zemin + cam kartlar + mor vurgu,
//! tema anahtarı Sistem/Açık/Koyu.

use crate::{agent_session, operator_session, EventSink, OperatorEvent, Opts};
use eframe::egui;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use ut_protocol::AgentCaps;

// ---------------------------------------------------------------------------
// Palet
// ---------------------------------------------------------------------------

fn bg() -> egui::Color32 {
    egui::Color32::from_rgb(11, 13, 19)
}
fn surface() -> egui::Color32 {
    egui::Color32::from_rgb(21, 24, 32)
}
fn border() -> egui::Color32 {
    egui::Color32::from_rgb(38, 43, 56)
}
fn accent() -> egui::Color32 {
    egui::Color32::from_rgb(124, 108, 240)
}
fn text() -> egui::Color32 {
    egui::Color32::from_rgb(231, 233, 239)
}
fn muted() -> egui::Color32 {
    egui::Color32::from_rgb(124, 131, 152)
}
fn ok() -> egui::Color32 {
    egui::Color32::from_rgb(34, 197, 94)
}
fn warn() -> egui::Color32 {
    egui::Color32::from_rgb(243, 194, 107)
}

fn visuals(dark: bool) -> egui::Visuals {
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    if dark {
        v.panel_fill = bg();
        v.window_fill = surface();
        v.extreme_bg_color = egui::Color32::from_rgb(14, 16, 23);
        v.override_text_color = Some(text());
        v.hyperlink_color = accent();
        v.selection.bg_fill = accent();
        v.selection.stroke = egui::Stroke::new(1.0_f32, text());
        v.widgets.noninteractive.bg_fill = surface();
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, border());
        v.widgets.inactive.bg_fill = egui::Color32::from_rgb(26, 30, 40);
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, border());
        v.widgets.hovered.bg_fill = egui::Color32::from_rgb(34, 39, 52);
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, accent());
        v.widgets.active.bg_fill = egui::Color32::from_rgb(42, 47, 64);
    }
    v
}

/// Kart çerçevesi (16 köşe, 18 iç boşluk).
fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(surface())
        .stroke(egui::Stroke::new(1.0_f32, border()))
        .corner_radius(egui::CornerRadius::same(16))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn label_upper(ui: &mut egui::Ui, s: &str) {
    ui.label(
        egui::RichText::new(s)
            .size(10.0)
            .color(muted())
            .strong(),
    );
}

/// Küçük etiket hapı (rol, durum).
fn pill(ui: &mut egui::Ui, text: &str, fg: egui::Color32, bg_fill: egui::Color32) {
    egui::Frame::new()
        .fill(bg_fill)
        .stroke(egui::Stroke::new(1.0_f32, fg.gamma_multiply(0.35)))
        .corner_radius(egui::CornerRadius::same(20))
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(11.0).color(fg));
        });
}

fn chip(ui: &mut egui::Ui, key: &str, value: &str) {
    egui::Frame::new()
        .fill(egui::Color32::from_rgb(26, 30, 40))
        .stroke(egui::Stroke::new(1.0_f32, border()))
        .corner_radius(egui::CornerRadius::same(11))
        .inner_margin(egui::Margin::symmetric(11, 8))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.label(egui::RichText::new(key).size(9.0).color(muted()));
                ui.label(egui::RichText::new(value).size(15.0).strong());
            });
        });
}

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
    fn resolve(self) -> bool {
        match self {
            Theme::Light => false,
            Theme::Dark => true,
            Theme::System => windows_prefers_dark(),
        }
    }
}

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
    /// Oturum görevini iptal edebilmek için kalıcı runtime.
    rt: Option<std::sync::Arc<tokio::runtime::Runtime>>,
    task: Option<tokio::task::JoinHandle<()>>,
    /// "Yeni lobi" için son oturum seçenekleri.
    last_opts: Option<Opts>,
    /// Test kancası: `UT_GUI_AUTO_LOBBY=<sn>` ile lobiyi otomatik yenile.
    auto_lobby: Option<std::time::Duration>,
    last_spawn: Option<std::time::Instant>,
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
            rt: None,
            task: None,
            last_opts: None,
            auto_lobby: std::env::var("UT_GUI_AUTO_LOBBY")
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|v| *v > 0)
                .map(std::time::Duration::from_secs),
            last_spawn: None,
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
                    println!("PAIRING CODE: {code}");
                    println!("KURTARMA: {recovery}");
                    self.code = code;
                    self.recovery = recovery;
                    self.state = "karşı taraf bekleniyor".into();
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
                    self.state = "bağlı".into();
                    self.caps = Some(c);
                }
            }
        }
    }

    fn runtime(&mut self) -> Option<std::sync::Arc<tokio::runtime::Runtime>> {
        if self.rt.is_none() {
            match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
                Ok(rt) => self.rt = Some(std::sync::Arc::new(rt)),
                Err(e) => {
                    self.log(format!("runtime kurulamadı: {e}"));
                    return None;
                }
            }
        }
        self.rt.clone()
    }

    fn spawn_session(&mut self, opts: Opts, role: Role) {
        // Eski oturum varsa iptal et (yeni lobi / yeniden bağlanma).
        if let Some(t) = self.task.take() {
            t.abort();
        }
        let Some(rt) = self.runtime() else { return };
        let (tx, rx) = channel::<OperatorEvent>();
        let sink: EventSink = Arc::new(move |e: OperatorEvent| {
            let _ = tx.send(e);
        });
        self.rx = Some(rx);
        self.running = true;
        self.last_opts = Some(opts.clone());
        self.last_spawn = Some(std::time::Instant::now());
        self.task = Some(rt.spawn(async move {
            let r = match role {
                Role::Operator => operator_session(opts, None, sink).await.map(|_| ()),
                Role::Agent => agent_session(opts, sink).await.map(|_| ()),
            };
            if let Err(e) = r {
                eprintln!("oturum kapandı: {e}");
            }
        }));
    }

    /// Yeni lobi: eski oturumu iptal edip sıfırdan kod üretir.
    fn new_lobby(&mut self) {
        let Some(opts) = self.last_opts.clone() else {
            self.log("oturum seçeneği yok");
            return;
        };
        self.caps = None;
        self.code.clear();
        self.recovery.clear();
        self.rtts.clear();
        self.copied_at = None;
        self.state = "yeni lobi açılıyor…".into();
        self.log("yeni lobi isteniyor…");
        self.spawn_session(opts, Role::Operator);
    }

    fn connected(&self) -> bool {
        self.caps.is_some()
    }
}

// ---------------------------------------------------------------------------
// Çizim
// ---------------------------------------------------------------------------

impl eframe::App for Ui {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dark = self.theme.resolve();
        if self.applied_dark != Some(dark) {
            ctx.set_visuals(visuals(dark));
            self.applied_dark = Some(dark);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        self.pump();

        // Test kancası: UT_GUI_AUTO_LOBBY=<sn> ile lobi otomatik yenilenir.
        if let (Some(every), Some(last)) = (self.auto_lobby, self.last_spawn) {
            if self.role == Role::Operator && last.elapsed() >= every {
                self.new_lobby();
            }
        }

        // — üst bar —
        egui::TopBottomPanel::top("top")
            .frame(
                egui::Frame::new()
                    .fill(surface())
                    .inner_margin(egui::Margin::symmetric(18, 12)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("UZAK TUNER").size(12.0).strong());
                    pill(
                        ui,
                        if self.role == Role::Operator {
                            "OPERATÖR"
                        } else {
                            "AJAN"
                        },
                        accent(),
                        accent().gamma_multiply(0.18),
                    );
                    if self.connected() {
                        // RTT yalnız operatörde ölçülür (kalp atışı gönderen taraf).
                        let t = if self.role == Role::Operator && self.rtt() > 0.0 {
                            format!("Bağlı · {:.1} ms", self.rtt())
                        } else {
                            "Bağlı".to_string()
                        };
                        pill(ui, &t, ok(), ok().gamma_multiply(0.12));
                    } else {
                        pill(ui, "Bekliyor", muted(), egui::Color32::from_rgb(26, 30, 40));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(concat!("v", env!("CARGO_PKG_VERSION"))).size(10.0).color(muted()));
                        if self.role == Role::Operator {
                            ui.add_space(8.0);
                            if ui
                                .add(
                                    egui::Button::new(egui::RichText::new("Yeni lobi").size(11.0))
                                        .fill(egui::Color32::TRANSPARENT)
                                        .stroke(egui::Stroke::new(1.0_f32, border()))
                                        .corner_radius(egui::CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                self.new_lobby();
                            }
                        }
                        ui.add_space(8.0);
                        // tema segmenti
                        egui::Frame::new()
                            .fill(egui::Color32::from_rgb(26, 30, 40))
                            .stroke(egui::Stroke::new(1.0_f32, border()))
                            .corner_radius(egui::CornerRadius::same(9))
                            .inner_margin(egui::Margin::symmetric(3, 3))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    for t in [Theme::System, Theme::Light, Theme::Dark] {
                                        let on = self.theme == t;
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    egui::RichText::new(t.label()).size(10.0),
                                                )
                                                .fill(if on { surface() } else { egui::Color32::TRANSPARENT })
                                                .stroke(egui::Stroke::NONE)
                                                .corner_radius(egui::CornerRadius::same(7)),
                                            )
                                            .clicked()
                                        {
                                            self.theme = t;
                                        }
                                    }
                                });
                            });
                    });
                });
            });

        // — günlük —
        egui::TopBottomPanel::bottom("log")
            .resizable(false)
            .exact_height(92.0)
            .frame(
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(9, 11, 16))
                    .inner_margin(egui::Margin::symmetric(18, 8)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in self.logs.iter().rev().take(40).rev() {
                            ui.label(
                                egui::RichText::new(line)
                                    .monospace()
                                    .size(10.5)
                                    .color(muted()),
                            );
                        }
                    });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(bg()).inner_margin(egui::Margin::symmetric(18, 16)))
            .show(ctx, |ui| match self.role {
                Role::Operator => self.draw_operator(ui),
                Role::Agent => self.draw_agent(ui),
            });
    }
}

impl Ui {
    fn rtt(&self) -> f64 {
        self.rtts.last().copied().unwrap_or(0.0)
    }

    fn draw_operator(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_width();
        let gap = 14.0;
        let left_w = (full * 0.55).max(340.0).min(full - 300.0);
        let right_w = (full - left_w - gap).max(280.0);
        ui.horizontal_top(|ui| {
            // ---- sol kart: kod ----
            ui.allocate_ui_with_layout(
                egui::vec2(left_w, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                card(ui, |ui| {
                    label_upper(ui, "MÜŞTERİYE GÖNDER");
                    ui.add_space(8.0);
                    if self.code.is_empty() {
                        ui.label(egui::RichText::new("…").size(24.0).color(muted()));
                    } else {
                        // Grupları 3 satıra dengeli dağıt (13 grup → 5/4/4).
                        let font = 24.0_f32;
                        let groups: Vec<&str> = self.code.split('-').collect();
                        let n = groups.len().max(1);
                        let lines = 3.min(n);
                        let base = n / lines;
                        let rem = n % lines;
                        let mut idx = 0usize;
                        for i in 0..lines {
                            let take = base + usize::from(i < rem);
                            let line = groups[idx..idx + take].join("-");
                            idx += take;
                            ui.label(
                                egui::RichText::new(line)
                                    .monospace()
                                    .size(font)
                                    .color(text())
                                    .line_height(Some(font * 1.35)),
                            );
                        }
                    }
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new("Müşteri Agent'ta yapıştırıp Bağlan'a basar · 120 s")
                            .size(10.5)
                            .color(muted()),
                    );
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        let copy = ui.add(
                            egui::Button::new(egui::RichText::new("Kodu kopyala").size(12.0))
                                .fill(accent())
                                .corner_radius(egui::CornerRadius::same(10))
                                .min_size(egui::vec2(140.0, 34.0)),
                        );
                        if copy.clicked() && !self.code.is_empty() {
                            ui.ctx().copy_text(self.code.clone());
                            self.copied_at = Some(std::time::Instant::now());
                        }
                        if let Some(t) = self.copied_at {
                            if t.elapsed().as_secs() < 3 {
                                ui.label(egui::RichText::new("kopyalandı").size(10.5).color(ok()));
                            }
                        }
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new("Kurtarma ⧉").size(12.0))
                                    .fill(egui::Color32::TRANSPARENT)
                                    .stroke(egui::Stroke::new(1.0_f32, border()))
                                    .corner_radius(egui::CornerRadius::same(10)),
                            )
                            .clicked()
                            && !self.recovery.is_empty()
                        {
                            ui.ctx().copy_text(self.recovery.clone());
                            self.log("kurtarma bilgisi kopyalandı");
                        }
                    });
                });
                },
            );

            ui.add_space(gap);

            // ---- sağ kolon ----
            ui.allocate_ui_with_layout(
                egui::vec2(right_w, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    self.card_connection(ui);
                    ui.add_space(12.0);
                    self.card_caps(ui);
                    ui.add_space(12.0);
                    self.card_modes(ui);
                },
            );
        });
    }

    fn card_connection(&mut self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            label_upper(ui, "BAĞLANTI");
            ui.add_space(8.0);
            let avg = if self.rtts.is_empty() {
                0.0
            } else {
                self.rtts.iter().sum::<f64>() / self.rtts.len() as f64
            };
            ui.horizontal(|ui| {
                chip(ui, "RTT", &format!("{:.1} ms", self.rtt()));
                chip(ui, "ORT", &format!("{avg:.1} ms"));
                chip(ui, "ÖLÇÜM", &format!("{}", self.rtts.len()));
            });
            self.sparkline(ui);
        });
    }

    fn sparkline(&self, ui: &mut egui::Ui) {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::hover());
        if self.rtts.is_empty() {
            ui.painter().text(
                rect.left_center(),
                egui::Align2::LEFT_CENTER,
                "henüz ölçüm yok",
                egui::FontId::proportional(10.5),
                muted(),
            );
            return;
        }
        let max = self.rtts.iter().cloned().fold(0.0_f64, f64::max).max(1.0);
        let n = self.rtts.len();
        let w = rect.width() / n as f32;
        for (i, v) in self.rtts.iter().enumerate() {
            let h = (*v / max) as f32 * rect.height();
            let x = rect.left() + i as f32 * w;
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(x, rect.bottom() - h),
                    egui::pos2(x + (w * 0.65).max(1.0), rect.bottom()),
                ),
                egui::CornerRadius::same(2),
                accent().gamma_multiply(0.85),
            );
        }
    }

    fn card_caps(&mut self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            label_upper(ui, "ARAÇ TARAFI");
            ui.add_space(8.0);
            match self.caps.clone() {
                None => {
                    ui.label(
                        egui::RichText::new("ajan bağlanınca otomatik algılanır")
                            .size(11.0)
                            .color(muted()),
                    );
                }
                Some(c) => {
                    ui.label(
                        egui::RichText::new(format!("{} · {}", c.os, c.bitness))
                            .size(10.0)
                            .color(muted()),
                    );
                    ui.add_space(4.0);
                    if c.pdu.is_empty() && c.j2534.is_empty() {
                        ui.label(
                            egui::RichText::new("sürücü/adaptör bulunamadı")
                                .size(11.0)
                                .color(warn()),
                        );
                    }
                    for p in &c.pdu {
                        ui.horizontal(|ui| {
                            let col = if p.loadable { ok() } else { warn() };
                            ui.label(egui::RichText::new("●").size(9.0).color(col));
                            ui.label(egui::RichText::new(&p.name).size(11.5));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let arch = if p.bitness == "?" { "" } else { &p.bitness };
                                    let note = if p.loadable {
                                        arch.to_string()
                                    } else if arch.is_empty() {
                                        "x86 helper".to_string()
                                    } else {
                                        format!("{arch} · x86 helper")
                                    };
                                    ui.label(egui::RichText::new(note).size(9.5).color(warn()));
                                },
                            );
                        });
                    }
                    for j in &c.j2534 {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("●").size(9.0).color(ok()));
                            ui.label(egui::RichText::new(j).size(11.5));
                        });
                    }
                }
            }
        });
    }

    fn card_modes(&mut self, ui: &mut egui::Ui) {
        let caps = self.caps.clone();
        let pending = caps.is_none();
        let dpdu_ok = caps.as_ref().map(|c| !c.pdu.is_empty()).unwrap_or(false);
        let j2534_ok = caps.as_ref().map(|c| !c.j2534.is_empty()).unwrap_or(false);
        let doip_ok = caps.as_ref().map(|c| c.doip_target.is_some()).unwrap_or(false);

        card(ui, |ui| {
            label_upper(ui, "MOD");
            ui.add_space(8.0);
            for (label, ok, why) in [
                (
                    "D-PDU (Native) · VAS5054A / 6154A",
                    dpdu_ok,
                    if pending { "ajan bekleniyor" } else { "sağlayıcı yok" },
                ),
                (
                    "Direct DoIP · ODIS / ISTA",
                    doip_ok,
                    if pending { "ajan bekleniyor" } else { "hedef yok" },
                ),
                (
                    "J2534 PassThru 04.04",
                    j2534_ok,
                    if pending { "ajan bekleniyor" } else { "kayıt yok" },
                ),
            ] {
                let mut on = ok;
                egui::Frame::new()
                    .fill(if on {
                        accent().gamma_multiply(0.12)
                    } else {
                        egui::Color32::from_rgb(24, 27, 36)
                    })
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        if on { accent().gamma_multiply(0.55) } else { border() },
                    ))
                    .corner_radius(egui::CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(ok, egui::Checkbox::without_text(&mut on))
                                .clicked()
                            {
                                self.log(format!("mod seçildi: {label}"));
                            }
                            ui.label(
                                egui::RichText::new(label)
                                    .size(11.5)
                                    .color(if ok { text() } else { muted() }),
                            );
                            if !ok {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(why).size(9.5).color(muted()),
                                        );
                                    },
                                );
                            }
                        });
                    });
                ui.add_space(6.0);
            }
        });
    }

    fn draw_agent(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_width();
        let gap = 14.0;
        let left_w = (full * 0.55).max(340.0).min(full - 300.0);
        let right_w = (full - left_w - gap).max(280.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(left_w, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                card(ui, |ui| {
                    label_upper(ui, "TEKNİSYEN KODU");
                    ui.add_space(8.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.input)
                            .hint_text("ZZZZZ-QQ7KP-…")
                            .desired_width(f32::INFINITY)
                            .font(egui::FontId::monospace(13.0)),
                    );
                    ui.add_space(10.0);
                    let mut connect = false;
                    ui.horizontal(|ui| {
                        let can = !self.input.trim().is_empty() && !self.running;
                        if ui
                            .add_enabled(
                                can,
                                egui::Button::new(egui::RichText::new("Bağlan").size(12.0))
                                    .fill(accent())
                                    .corner_radius(egui::CornerRadius::same(10))
                                    .min_size(egui::vec2(130.0, 34.0)),
                            )
                            .clicked()
                        {
                            connect = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new("Yapıştır").size(12.0))
                                    .fill(egui::Color32::TRANSPARENT)
                                    .stroke(egui::Stroke::new(1.0_f32, border()))
                                    .corner_radius(egui::CornerRadius::same(10)),
                            )
                            .clicked()
                        {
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
                            ui.label(
                                egui::RichText::new("oturum açık").size(10.5).color(ok()),
                            );
                        }
                    });
                    if connect {
                        let mut opts = Opts::empty();
                        opts.relay = self.base_relay.clone();
                        opts.code = Some(self.input.trim().to_string());
                        self.log("bağlanılıyor…");
                        if self.protect_sleep {
                            let okk = sleep_guard(true);
                            self.log(if okk {
                                "uyku engellendi"
                            } else {
                                "uyku engellenemedi"
                            });
                        }
                        self.spawn_session(opts, Role::Agent);
                    }

                    ui.add_space(14.0);
                    ui.separator();
                    ui.add_space(10.0);
                    label_upper(ui, "OTURUM KORUMASI");
                    ui.add_space(6.0);
                    ui.checkbox(&mut self.protect_sleep, "Uykuyu engelle");
                    let wu = ui.checkbox(&mut self.protect_wu, "Windows Update 7 gün duraklat");
                    if wu.changed() && self.protect_wu {
                        match pause_windows_update(7) {
                            Ok(()) => self.log("Update 7 gün duraklatıldı"),
                            Err(e) => {
                                self.protect_wu = false;
                                self.log(format!("Update duraklatılamadı: {e}"));
                            }
                        }
                    }
                });
                },
            );

            ui.add_space(gap);
            ui.allocate_ui_with_layout(
                egui::vec2(right_w, ui.available_height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    card(ui, |ui| {
                        label_upper(ui, "ARACINDAKİ ADAPTÖR");
                        ui.add_space(8.0);
                        match self.caps.clone() {
                            None => {
                                ui.label(
                                    egui::RichText::new("bağlanınca otomatik algılanır")
                                        .size(11.0)
                                        .color(muted()),
                                );
                            }
                            Some(c) => {
                                if c.pdu.is_empty() && c.j2534.is_empty() {
                                    ui.label(
                                        egui::RichText::new(
                                            "sürücü bulunamadı — OBD adaptörünü takın",
                                        )
                                        .size(11.0)
                                        .color(warn()),
                                    );
                                }
                                for p in &c.pdu {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("●")
                                                .size(9.0)
                                                .color(if p.loadable { ok() } else { warn() }),
                                        );
                                        ui.label(egui::RichText::new(&p.name).size(11.5));
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let arch = if p.bitness == "?" {
                                                    String::new()
                                                } else {
                                                    p.bitness.clone()
                                                };
                                                ui.label(
                                                    egui::RichText::new(arch)
                                                        .size(9.5)
                                                        .color(muted()),
                                                );
                                            },
                                        );
                                    });
                                }
                                for j in &c.j2534 {
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new("●").size(9.0).color(ok()));
                                        ui.label(egui::RichText::new(j).size(11.5));
                                    });
                                }
                            }
                        }
                    });
                },
            );
        });
    }
}

fn run_ui(title: &str, ui: Ui) -> anyhow::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 720.0])
            .with_min_inner_size([820.0, 560.0])
            .with_title(title),
        ..Default::default()
    };
    let dark = ui.theme.resolve();
    eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(visuals(dark));
            Ok(Box::new(ui))
        }),
    )
    .map_err(|e| anyhow::anyhow!("pencere açılamadı: {e}"))
}

pub fn run_operator(opts: Opts) -> anyhow::Result<()> {
    let mut ui = Ui::new(Role::Operator, opts.relay.clone());
    let mut o = opts;
    o.pings = 0;
    if o.dpdu_listen.is_none() && o.doip_listen.is_none() {
        o.dpdu_listen = Some("127.0.0.1:27900".to_string());
    }
    ui.spawn_session(o, Role::Operator);
    run_ui("Uzak Tuner · Operator", ui)
}

pub fn run_agent(opts: Opts) -> anyhow::Result<()> {
    let mut ui = Ui::new(Role::Agent, opts.relay.clone());
    if let Some(code) = opts.code.clone() {
        ui.input = code;
        let mut o = opts;
        o.gui = false;
        ui.log("bağlanılıyor (kod hazır)…");
        ui.spawn_session(o, Role::Agent);
    }
    run_ui("Uzak Tuner · Agent", ui)
}
