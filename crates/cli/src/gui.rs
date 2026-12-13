//! Operatör GUI'si (egui/eframe) — `--features gui` ile derlenir.
//!
//! Oturum mantığı CLI ile **aynı** `operator_session` fonksiyonudur; GUI yalnız olayları
//! dinleyip çizer. Böylece iki arayüz arasında davranış farkı oluşmaz.

use crate::{operator_session, EventSink, OperatorEvent, Opts};
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Dpdu,
    Doip,
    Both,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Mode::Dpdu => "D-PDU / J2534 (127.0.0.1:27900)",
            Mode::Doip => "Direct DoIP (127.0.0.1:13400)",
            Mode::Both => "D-PDU + DoIP (ikisi birden)",
        }
    }
    fn listeners(self) -> (Option<String>, Option<String>) {
        match self {
            Mode::Dpdu => (Some("127.0.0.1:27900".into()), None),
            Mode::Doip => (None, Some("127.0.0.1:13400".into())),
            Mode::Both => (
                Some("127.0.0.1:27900".into()),
                Some("127.0.0.1:13400".into()),
            ),
        }
    }
}

struct GuiApp {
    rx: Receiver<OperatorEvent>,
    code: String,
    recovery: String,
    state: String,
    listeners: Vec<String>,
    logs: Vec<String>,
    rtts: Vec<f64>,
    relay: String,
    mode: Mode,
    stop: Arc<AtomicBool>,
    copied_at: Option<std::time::Instant>,
}

impl GuiApp {
    fn new(relay: String, mode: Mode) -> (Self, Opts, EventSink) {
        let (tx, rx) = channel::<OperatorEvent>();
        let sink: EventSink = Arc::new(move |e: OperatorEvent| {
            let _ = tx.send(e);
        });
        let stop = Arc::new(AtomicBool::new(false));
        let (dpdu, doip) = mode.listeners();
        let opts = Opts {
            relay: relay.clone(),
            code: None,
            name: "operator".into(),
            pings: 0,
            dpdu_listen: dpdu,
            doip_listen: doip,
            ..Opts::empty()
        };
        (
            Self {
                rx,
                code: String::new(),
                recovery: String::new(),
                state: "lobi açılıyor…".into(),
                listeners: Vec::new(),
                logs: Vec::new(),
                rtts: Vec::new(),
                relay,
                mode,
                stop,
                copied_at: None,
            },
            opts,
            sink,
        )
    }

    fn pump(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                OperatorEvent::Code { code, recovery } => {
                    self.code = code;
                    self.recovery = recovery;
                    self.state = "kod hazır · ajan bekleniyor".into();
                }
                OperatorEvent::State(s) => {
                    self.state = s.clone();
                    self.push_log(s);
                }
                OperatorEvent::Log(s) => self.push_log(s),
                OperatorEvent::Listener(s) => self.listeners.push(s),
                OperatorEvent::Rtt(ms) => {
                    self.rtts.push(ms);
                    if self.rtts.len() > 32 {
                        self.rtts.remove(0);
                    }
                }
            }
        }
    }

    fn push_log(&mut self, s: String) {
        let stamp = chrono_like();
        self.logs.push(format!("{stamp}  {s}"));
        if self.logs.len() > 200 {
            self.logs.remove(0);
        }
    }

    fn last_rtt(&self) -> f64 {
        self.rtts.last().copied().unwrap_or(0.0)
    }
}

/// Saat tabanlı kısa zaman damgası (harici crate yok).
fn chrono_like() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let s = now % 86400;
    format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}

impl eframe::App for GuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump();
        ctx.request_repaint_after(std::time::Duration::from_millis(200));

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let dot = if self.rtts.is_empty() { "○" } else { "●" };
                ui.colored_label(egui::Color32::from_rgb(61, 220, 132), dot);
                ui.heading("Uzak Tuner · Operator");
                ui.separator();
                ui.label(&self.relay);
                if !self.rtts.is_empty() {
                    ui.separator();
                    ui.label(format!("{:.1} ms", self.last_rtt()));
                }
            });
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.columns(2, |cols| {
                // --- sol: kod ---
                let ui = &mut cols[0];
                ui.label(egui::RichText::new("EŞLEŞME KODU").small().weak());
                if self.code.is_empty() {
                    ui.label("…");
                } else {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&self.code).size(17.0).monospace(),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Kodu kopyala").clicked() {
                        ui.ctx().copy_text(self.code.clone());
                        self.copied_at = Some(std::time::Instant::now());
                    }
                    if ui.button("Yeni lobi").clicked() {
                        self.state = "yeni lobi için uygulamayı yeniden başlat".into();
                    }
                    if ui.button("Kapat").clicked() {
                        self.stop.store(true, Ordering::Relaxed);
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                if let Some(t) = self.copied_at {
                    if t.elapsed().as_secs() < 3 {
                        ui.colored_label(
                            egui::Color32::from_rgb(61, 220, 132),
                            "kopyalandı",
                        );
                    }
                }
                ui.add_space(8.0);
                ui.separator();
                ui.label(egui::RichText::new("KURTARMA").small().weak());
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(if self.recovery.is_empty() {
                            "…"
                        } else {
                            &self.recovery
                        })
                        .monospace()
                        .size(11.0),
                    )
                    .wrap(),
                );
                ui.label(
                    egui::RichText::new("Kopmada bu satırı `--resume` ile yapıştır")
                        .small()
                        .weak(),
                );

                // --- sağ: durum + mod ---
                let ui = &mut cols[1];
                ui.label(egui::RichText::new("DURUM").small().weak());
                ui.label(&self.state);
                for l in &self.listeners {
                    ui.label(egui::RichText::new(l).small().weak());
                }
                ui.add_space(6.0);
                if !self.rtts.is_empty() {
                    let max = self.rtts.iter().cloned().fold(0.0_f64, f64::max).max(1.0);
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 28.0),
                        egui::Sense::hover(),
                    );
                    let n = self.rtts.len();
                    let w = rect.width() / n as f32;
                    for (i, v) in self.rtts.iter().enumerate() {
                        let h = (*v / max) as f32 * rect.height();
                        let x = rect.left() + i as f32 * w;
                        ui.painter().rect_filled(
                            egui::Rect::from_min_max(
                                egui::pos2(x, rect.bottom() - h),
                                egui::pos2(x + w * 0.7, rect.bottom()),
                            ),
                            1.0,
                            egui::Color32::from_rgb(120, 160, 255),
                        );
                    }
                }
                ui.add_space(8.0);
                ui.separator();
                ui.label(egui::RichText::new("ADAPTÖR MODU").small().weak());
                for m in [Mode::Dpdu, Mode::Doip, Mode::Both] {
                    if ui.radio(self.mode == m, m.label()).clicked() {
                        self.mode = m;
                        self.push_log("mod değişti — yeniden başlatınca etkin".into());
                    }
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.label(egui::RichText::new("OTURUM GÜNLÜĞÜ").small().weak());
            egui::ScrollArea::vertical()
                .max_height(180.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &self.logs {
                        ui.label(egui::RichText::new(line).monospace().size(11.0));
                    }
                });
        });
    }
}

/// GUI'yi başlatır: arka planda oturum, önde pencere.
pub fn run(opts: Opts) -> anyhow::Result<()> {
    let relay = opts.relay.clone();
    let mode = Mode::Dpdu;
    let (app, session_opts, sink) = GuiApp::new(relay, mode);

    // Oturum ayrı iş parçacığında kendi tokio runtime'ı ile çalışır.
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(e) => {
                eprintln!("runtime: {e}");
                return;
            }
        };
        rt.block_on(async move {
            if let Err(e) = operator_session(session_opts, None, sink).await {
                eprintln!("oturum kapandı: {e}");
            }
        });
    });

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 620.0])
            .with_min_inner_size([720.0, 480.0])
            .with_title("Uzak Tuner · Operator"),
        ..Default::default()
    };
    eframe::run_native(
        "Uzak Tuner · Operator",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("pencere açılamadı: {e}"))
}
