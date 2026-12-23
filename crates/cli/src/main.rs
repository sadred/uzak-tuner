//! Uzak Tuner CLI — relay/operator/agent, uçtan uca demo ve öz-test.

mod wsio;
#[cfg(feature = "gui")]
mod gui;

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use rustls_pki_types::ServerName;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, connect_async_tls_with_config, Connector, MaybeTlsStream, WebSocketStream};

use ut_protocol::{
    format_pairing_code, parse_pairing_code, AppMsg, PairingSecret, RelayClientMsg, RelayServerMsg,
    ResumeToken, Role, Route, RELAY_PROTOCOL_VERSION,
};
use ut_secure::{AuthConfig, FramedStream};
use wsio::WsIo;

/// Varsayılan relay: üretim adresi `wss://relay.denizligaraj.com/ws`.
/// Yerel testler `--relay ws://127.0.0.1:PORT/ws` geçer; `UT_RELAY_URL` bu değeri çalışma anında ezer.
const DEFAULT_RELAY: &str = "wss://relay.denizligaraj.com/ws";

fn default_relay() -> String {
    std::env::var("UT_RELAY_URL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_relay())
}

/// `UT_CA_FILE` verilirse wss bağlantısı o CA ile doğrulanır (kendi imzalı/özel CA kurulumları).
/// Verilmezse `wss://` genel kök sertifikalarla (webpki) doğrulanır.
fn tls_client_config() -> Result<Option<rustls::ClientConfig>> {
    let ca = std::env::var("UT_CA_FILE").ok().filter(|s| !s.is_empty());
    let Some(ca) = ca else { return Ok(None) };
    let data = std::fs::read(&ca).with_context(|| format!("CA dosyası okunamadı: {ca}"))?;
    let mut roots = rustls::RootCertStore::empty();
    let mut rd = std::io::BufReader::new(&data[..]);
    let mut n = 0usize;
    for cert in rustls_pemfile::certs(&mut rd) {
        let cert = cert.map_err(|e| anyhow!("CA PEM çözülemedi: {e}"))?;
        roots.add(cert).map_err(|e| anyhow!("CA eklenemedi: {e}"))?;
        n += 1;
    }
    if n == 0 {
        bail!("CA dosyasında sertifika yok: {ca}");
    }
    println!("TLS: özel CA kullanılıyor ({ca}, {n} sertifika)");
    Ok(Some(
        rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ))
}

/// Relay'e bağlanır: `ws://` düz, `wss://` TLS (özel CA destekli).
async fn ws_connect(
    url: &str,
) -> Result<(
    WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>,
    tokio_tungstenite::tungstenite::handshake::client::Response,
)> {
    if let Some(cfg) = tls_client_config()? {
        let connector = Connector::Rustls(std::sync::Arc::new(cfg));
        return connect_async_tls_with_config(url, None, false, Some(connector))
            .await
            .with_context(|| format!("relay'e bağlanılamadı (TLS): {url}"));
    }
    connect_async(url)
        .await
        .with_context(|| format!("relay'e bağlanılamadı: {url}"))
}




// ---------------------------------------------------------------------------
// Operatör olayları: CLI yazdırır, GUI (--features gui) ekrana basar.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum OperatorEvent {
    /// Eşleşme kodu ve kurtarma satırı hazır.
    Code { code: String, recovery: String },
    /// Durum değişti ("bekliyor", "bağlandı", "kimlik", "kapandı").
    State(String),
    /// Serbest günlük satırı.
    Log(String),
    /// Ölçülen tur süresi (ms).
    Rtt(f64),
    /// Yerel köprü bilgisi (D-PDU/J2534/DoIP dinleme adresi).
    Listener(String),
    /// Karşı tarafın envanteri (araç tarafında ne kurulu).
    Caps(ut_protocol::AgentCaps),
}

pub type EventSink = std::sync::Arc<dyn Fn(OperatorEvent) + Send + Sync>;

/// Terminale yazan varsayılan sink.
pub fn print_sink() -> EventSink {
    std::sync::Arc::new(|e: OperatorEvent| match e {
        OperatorEvent::Code { code, recovery } => {
            println!("PAIRING CODE: {code}");
            println!("KURTARMA: {recovery}");
            // Otomasyon/atölye entegrasyonu: kod dosyaya da yazılabilir.
            if let Ok(path) = std::env::var("UT_CODE_FILE") {
                let _ = std::fs::write(&path, format!("{code}\n{recovery}\n"));
            }
        }
        OperatorEvent::State(s) => println!("{s}"),
        OperatorEvent::Log(s) => println!("{s}"),
        OperatorEvent::Listener(s) => println!("{s}"),
        OperatorEvent::Rtt(ms) => println!("pong · {ms:.1} ms"),
        OperatorEvent::Caps(c) => println!("{}", format_caps(&c)),
    })
}

impl Opts {
    /// GUI gibi programatik kurulumlar için boş varsayılan.
    pub fn empty() -> Self {
        Self {
            relay: default_relay(),
            code: None,
            name: "operator".into(),
            pings: 0,
            dpdu_listen: None,
            dpdu_connect: None,
            doip_listen: None,
            vendor: None,
            helper: None,
            passthru: None,
            doip_target: None,
            resume: None,
            once: false,
            gui: false,
        }
    }
}

#[derive(Clone)]
struct Opts {
    relay: String,
    code: Option<String>,
    pings: u64,
    name: String,
    dpdu_listen: Option<String>,
    dpdu_connect: Option<String>,
    vendor: Option<String>,
    helper: Option<String>,
    passthru: Option<String>,
    doip_listen: Option<String>,
    doip_target: Option<String>,
    resume: Option<String>,
    once: bool,
    gui: bool,
}

fn parse_opts(args: &[String]) -> Opts {
    let mut o = Opts {
        relay: DEFAULT_RELAY.to_string(),
        code: None,
        pings: 5,
        name: "uzak-tuner".to_string(),
        dpdu_listen: None,
        dpdu_connect: None,
        vendor: None,
        helper: None,
        passthru: None,
        doip_listen: None,
        doip_target: None,
        resume: None,
        once: false,
        gui: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--relay" => o.relay = it.next().cloned().unwrap_or(o.relay),
            "--code" => o.code = it.next().cloned(),
            "--pings" => o.pings = it.next().and_then(|v| v.parse().ok()).unwrap_or(o.pings),
            "--name" => o.name = it.next().cloned().unwrap_or(o.name),
            "--dpdu-listen" => o.dpdu_listen = it.next().cloned(),
            "--dpdu-connect" => o.dpdu_connect = it.next().cloned(),
            "--vendor" => o.vendor = it.next().cloned(),
            "--helper" => o.helper = it.next().cloned(),
            "--passthru" => o.passthru = it.next().cloned(),
            "--doip-listen" => o.doip_listen = it.next().cloned(),
            "--doip-target" => o.doip_target = it.next().cloned(),
            "--resume" => o.resume = it.next().cloned(),
            "--once" => o.once = true,
            "--gui" => o.gui = true,
            _ => {}
        }
    }
    o
}

/// Lobi aşaması: websocket üzerinden JSON kontrol; karşı taraf gelince websocket tünele devredilir.
async fn operator_session(
    o: Opts,
    announce: Option<tokio::sync::oneshot::Sender<String>>,
    sink: EventSink,
) -> Result<u64> {
    let (ws, _) = ws_connect(&o.relay).await?;
    let mut ws = ws;

    // --resume "EŞLEŞMEKODU|VERIFIERHEX": kopan oturuma aynı lobiyle geri dön.
    let (route, secret, verifier_hex, resumed) = match o.resume.as_deref() {
        Some(r) => {
            let (code_part, ver) = r
                .split_once('|')
                .ok_or_else(|| anyhow!("--resume biçimi: <PAIRING KODU>|<VERIFIER>"))?;
            let (route, secret) = parse_pairing_code(code_part)?;
            let msg = RelayClientMsg::ResumeLobby {
                protocol_version: RELAY_PROTOCOL_VERSION,
                route: route.as_str().to_string(),
                resume_token: ver.to_string(),
            };
            ws.send(Message::Text(serde_json::to_string(&msg)?)).await?;
            match next_json(&mut ws).await? {
                RelayServerMsg::LobbyResumed { route } => {
                    sink(OperatorEvent::State(format!("oturum devam ediyor: {route}")));
                }
                RelayServerMsg::Error { message } => bail!("devam edilemedi: {message}"),
                other => bail!("beklenmeyen relay yanıtı: {other:?}"),
            }
            (route, secret, ver.to_string(), true)
        }
        None => {
            let token = ResumeToken::generate();
            let create = RelayClientMsg::CreateLobby {
                protocol_version: RELAY_PROTOCOL_VERSION,
                resume_verifier: token.verifier_hex(),
            };
            ws.send(Message::Text(serde_json::to_string(&create)?)).await?;
            let route = match next_json(&mut ws).await? {
                RelayServerMsg::LobbyCreated { route } => Route::parse(&route)?,
                RelayServerMsg::Error { message } => bail!("relay hatası: {message}"),
                other => bail!("beklenmeyen relay yanıtı: {other:?}"),
            };
            (route, PairingSecret::generate(), token.verifier_hex(), false)
        }
    };

    let code = format_pairing_code(&route, &secret);
    sink(OperatorEvent::Code { code: code.clone(), recovery: format!("{code}|{verifier_hex}") });
    sink(OperatorEvent::Log(format!(
        "sadece ilk 10 karakter relay'e gitti: {route}"
    )));
    if resumed {
        println!("(devam eden oturum — ajan zaten bağlıysa beklemeden sürer)");
    }
    if let Some(tx) = announce {
        let _ = tx.send(code);
    }

    // Karşı tarafı bekle
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if Instant::now() > deadline {
            bail!("agent 120 s içinde bağlanmadı");
        }
        match next_json(&mut ws).await? {
            RelayServerMsg::PeerJoined { role } => {
                sink(OperatorEvent::State(format!("eşleşti: {role} bağlandı")));
                break;
            }
            RelayServerMsg::PeerLeft { reason } => {
                sink(OperatorEvent::Log(format!("peer ayrıldı: {reason}")))
            }
            other => println!("relay: {other:?}"),
        }
    }

    // Tünel: WSS içinde TLS 1.3 + HMAC kanıtı
    let (_, connector) = ut_secure::tls_pair()?;
    let io = WsIo::spawn(ws);
    let name = ServerName::try_from("uzak-tuner".to_string()).map_err(|e| anyhow!("sunucu adı: {e}"))?;
    let tls = connector.connect(name, io).await.context("TLS el sıkışması")?;
    let exporter = ut_secure::exporter_client(tls.get_ref().1)?;
    let mut tls = tls;

    let cfg = AuthConfig {
        secret,
        route: route.as_str().to_string(),
        role: Role::Operator,
        name: o.name.clone(),
    };
    let peer = ut_secure::handshake(&mut tls, &cfg, &exporter).await?;
    sink(OperatorEvent::State(format!(
        "kimlik doğrulandı: {} ({})",
        peer.name, peer.role
    )));

    let mut framed = FramedStream::new(tls);
    if o.dpdu_listen.is_some() || o.doip_listen.is_some() {
        local_serve(
            &mut framed,
            o.dpdu_listen.clone(),
            o.doip_listen.clone(),
            sink.clone(),
        )
        .await?;
    }
    let mut ok = 0u64;
    for i in 1..=o.pings {
        let t0 = Instant::now();
        framed.send(&AppMsg::Ping { nonce: i }).await?;
        match tokio::time::timeout(Duration::from_secs(10), framed.recv()).await {
            Ok(Ok(AppMsg::Pong { nonce, path: _ })) if nonce == i => {
                ok += 1;
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                sink(OperatorEvent::Rtt(ms));
            }
            Ok(Ok(AppMsg::Caps { caps })) => {
                sink(OperatorEvent::Log(format_caps(&caps)));
                sink(OperatorEvent::Caps(caps));
            }
            Ok(Ok(AppMsg::Pong { .. })) => {}
            Ok(Ok(other)) => sink(OperatorEvent::Log(format!("beklenmeyen mesaj: {other:?}"))),
            Ok(Err(e)) => bail!("kanal hatası: {e}"),
            Err(_) => bail!("pong zaman aşımı"),
        }
    }
    let _ = framed.send(&AppMsg::Error { message: "görüşme bitti".into() }).await;
    Ok(ok)
}

/// Ajan bağımlılıkları: vendor DLL / 32-bit helper / PassThru DLL / DoIP köprüsü.
///
/// Bağlantıdan bağımsız yüklendiği için kopma-sonrası yeniden bağlanmada yeniden yüklenmez
/// (vendor DLL durumu korunur, cihaz yeniden açılmaz).
struct AgentDeps {
    helper: Option<ut_agent::HelperClient>,
    vendor: Option<ut_agent::VendorApi>,
    passthru: Option<ut_agent::PassThruApi>,
    doip: Option<ut_agent::DoipLink>,
}

fn load_agent_deps(o: &Opts) -> Result<AgentDeps> {
    let helper = match (o.helper.as_deref(), o.vendor.as_deref()) {
        (Some("auto"), _) => {
            // Kendi mimarimize uymayan ilk kurulu provider'ı x86 helper ile kullan.
            let exe = std::env::current_exe()?;
            let helper_exe = exe
                .parent()
                .ok_or_else(|| anyhow!("exe klasörü yok"))?
                .join("ut-dpdu-helper.exe");
            let list = ut_agent::discover(None);
            let other = list
                .into_iter()
                .find(|p| p.exists && p.bitness.map(|b| !b.host()).unwrap_or(false));
            match other {
                Some(p) => {
                    if !helper_exe.exists() {
                        bail!("{} bulunamadı (helper'ı ajanın yanına koyun)", helper_exe.display());
                    }
                    println!("helper (auto): {} · vendor={}", p.short_name, p.path.display());
                    Some(ut_agent::HelperClient::spawn(&helper_exe, &p.path)?)
                }
                None => {
                    println!("helper (auto): farklı bitlikte kurulu provider yok, süreç içi mod");
                    None
                }
            }
        }
        (Some(h), Some(v)) => {
            let c = ut_agent::HelperClient::spawn(
                std::path::Path::new(h),
                std::path::Path::new(v),
            )?;
            println!("helper süreci başlatıldı: {h} · vendor={v}");
            Some(c)
        }
        (Some(_), None) => bail!("--helper için --vendor (DLL yolu) da gerekli"),
        _ => None,
    };

    let vendor = if helper.is_some() {
        None // vendor 32-bit helper sürecinde yüklü
    } else {
        match o.vendor.as_deref() {
            Some(path) => {
                let api = ut_agent::VendorApi::load(path)?;
                println!("vendor DLL yüklendi (süreç içi): {path}");
                Some(api)
            }
            None => None,
        }
    };

    let passthru = match o.passthru.as_deref() {
        Some(path) => {
            let api = ut_agent::PassThruApi::load(path)?;
            println!("PassThru DLL yüklendi: {path}");
            Some(api)
        }
        None => None,
    };

    let doip = o.doip_target.clone().map(ut_agent::DoipLink::new);
    if let Some(addr) = o.doip_target.as_deref() {
        println!("DoIP geçidi hedefi: {addr}");
    }

    Ok(AgentDeps { helper, vendor, passthru, doip })
}

/// Tek bağlantı ömrü: relay'e bağlan, kimlik doğrula, istekleri sun.
/// Kanal koptuğunda `Err` döner; `agent_session` yeniden dener.
async fn agent_serve(o: &Opts, deps: &mut AgentDeps, sink: EventSink) -> Result<()> {
    let code = o.code.clone().ok_or_else(|| anyhow!("--code gerekli"))?;
    let (route, secret) = parse_pairing_code(&code)?;

    let (ws, _) = ws_connect(&o.relay).await?;
    let mut ws = ws;
    let join = RelayClientMsg::JoinLobby {
        protocol_version: RELAY_PROTOCOL_VERSION,
        route: route.as_str().to_string(),
    };
    ws.send(Message::Text(serde_json::to_string(&join)?)).await?;

    loop {
        match next_json(&mut ws).await? {
            RelayServerMsg::LobbyJoined { role } => {
                sink(OperatorEvent::State(format!("lobiye katıldı: {role}")))
            }
            RelayServerMsg::PeerJoined { role } => {
                sink(OperatorEvent::State(format!("eşleşti: {role} bağlandı")));
                break;
            }
            RelayServerMsg::Error { message } => bail!("relay hatası: {message}"),
            other => println!("relay: {other:?}"),
        }
    }

    let (acceptor, _) = ut_secure::tls_pair()?;
    let io = WsIo::spawn(ws);
    let tls = acceptor.accept(io).await.context("TLS kabul")?;
    let exporter = ut_secure::exporter_server(tls.get_ref().1)?;
    let mut tls = tls;

    let cfg = AuthConfig {
        secret,
        route: route.as_str().to_string(),
        role: Role::Agent,
        name: o.name.clone(),
    };
    let peer = ut_secure::handshake(&mut tls, &cfg, &exporter).await?;
    sink(OperatorEvent::State(format!(
        "kimlik doğrulandı: {} ({})",
        peer.name, peer.role
    )));

    let mut framed = FramedStream::new(tls);
    let mut served = 0u64;
    // Envanteri hemen bildir: operatör modu buna göre seçer (tahmin yok).
    let caps = ut_protocol::AgentCaps {
        os: std::env::consts::OS.to_string(),
        bitness: if cfg!(target_pointer_width = "64") { "x64" } else { "x86" }.to_string(),
        pdu: {
            let mut list: Vec<ut_protocol::PduCaps> = ut_agent::discover(None)
                .into_iter()
                .map(|p| ut_protocol::PduCaps {
                    name: p.short_name.clone(),
                    path: p.path.display().to_string(),
                    bitness: p
                        .bitness
                        .map(|b| b.label().to_string())
                        .unwrap_or_else(|| "?".into()),
                    loadable: p.loadable_here(),
                })
                .collect();
            // --vendor ile açıkça verilen sağlayıcı, kök dosya (root XML) olmasa da
            // envanterde görünmeli: operatör modu buna göre açılır.
            if let Some(v) = o.vendor.as_deref() {
                let already = list.iter().any(|p| {
                    p.path.eq_ignore_ascii_case(v)
                });
                if !already {
                    let path = std::path::Path::new(v);
                    let bit = ut_agent::bitness(path);
                    let name = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "vendor".into());
                    list.insert(
                        0,
                        ut_protocol::PduCaps {
                            name,
                            path: v.to_string(),
                            bitness: bit
                                .map(|b| b.label().to_string())
                                .unwrap_or_else(|| "?".into()),
                            // Bitlik okunabildiyse kullanılabilir: aynı mimarise doğrudan,
                            // değilse x86 helper ile yüklenir.
                            loadable: bit.is_some(),
                        },
                    );
                }
            }
            list
        },
        j2534: ut_agent::passthru::j2534_devices(),
        doip_target: o.doip_target.clone(),
        helper: o.helper.clone(),
    };
    if let Err(e) = framed.send(&AppMsg::Caps { caps: caps.clone() }).await {
        eprintln!("envanter gönderilemedi: {e}");
    } else {
        sink(OperatorEvent::Caps(caps.clone()));
        sink(OperatorEvent::Log(format!(
            "envanter bildirildi: {} D-PDU sağlayıcı, {} J2534 cihaz{}",
            caps.pdu.len(),
            caps.j2534.len(),
            caps.doip_target
                .as_deref()
                .map(|t| format!(" · DoIP hedefi {t}"))
                .unwrap_or_default()
        )));
    }

    loop {
        match tokio::time::timeout(Duration::from_secs(30), framed.recv()).await {
            Ok(Ok(AppMsg::Ping { nonce })) => {
                served += 1;
                framed
                    .send(&AppMsg::Pong { nonce, path: "relay".to_string() })
                    .await?;
            }
            Ok(Ok(AppMsg::DoipFrame { request_id, frame_hex })) => {
                let reply_hex = match (deps.doip.as_mut(), ut_protocol::hex_decode(&frame_hex)) {
                    (Some(link), Some(raw)) => match link.exchange(&raw) {
                        Ok(bytes) => ut_protocol::hex_encode(&bytes),
                        Err(e) => {
                            eprintln!("ajan DoIP hatası: {e}");
                            String::new()
                        }
                    },
                    (None, _) => {
                        eprintln!("ajan: --doip-target verilmedi");
                        String::new()
                    }
                    (_, None) => {
                        eprintln!("ajan: DoIP hex çözülemedi");
                        String::new()
                    }
                };
                framed
                    .send(&AppMsg::DoipFrame { request_id, frame_hex: reply_hex })
                    .await?;
            }
            Ok(Ok(AppMsg::J2534Call { session_id, request_id, rpc_hex })) => {
                let reply_hex = match j2534_reply(&rpc_hex, deps.passthru.as_ref()) {
                    Ok(h) => h,
                    Err(e) => {
                        eprintln!("ajan J2534 hatası: {e}");
                        String::new()
                    }
                };
                framed
                    .send(&AppMsg::J2534Reply { session_id, request_id, rpc_hex: reply_hex })
                    .await?;
            }
            Ok(Ok(AppMsg::RpcCall { session_id, request_id, rpc_hex })) => {
                let reply = match dpdu_agent_reply(&rpc_hex, deps.vendor.as_ref(), deps.helper.as_mut()) {
                    Ok(h) => AppMsg::RpcReply { session_id, request_id, rpc_hex: h },
                    Err(e) => AppMsg::Error { message: format!("ajan D-PDU: {e}") },
                };
                framed.send(&reply).await?;
            }
            Ok(Ok(AppMsg::Error { message })) => {
                println!("operator kapattı: {message}");
                break;
            }
            Ok(Ok(other)) => println!("agent: {other:?}"),
            Ok(Err(_)) | Err(_) => break,
        }
    }
    Ok(())
}

async fn agent_session(o: Opts, sink: EventSink) -> Result<u64> {
    let mut deps = load_agent_deps(&o)?;
    if o.once {
        // Tek oturum: kopmada yeniden bağlanma (betikler/testler için).
        agent_serve(&o, &mut deps, sink.clone()).await?;
        return Ok(0);
    }
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        match agent_serve(&o, &mut deps, sink.clone()).await {
            Ok(()) => return Ok(0),
            Err(e) => {
                if attempt >= 5 {
                    return Err(e.context("5 denemeden sonra relay'e bağlanılamadı"));
                }
                let wait = 1u64 << attempt.min(4); // 2, 4, 8, 16 s
                sink(OperatorEvent::State(format!(
                    "bağlantı koptu ({e}); {wait} s sonra yeniden deneniyor (deneme {attempt}/5)"
                )));
                tokio::time::sleep(Duration::from_secs(wait)).await;
                deps.doip.as_mut().map(|d| d.reset());
            }
        }
    }
}

async fn next_json(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
) -> Result<RelayServerMsg> {
    loop {
        let msg = ws.next().await.ok_or_else(|| anyhow!("relay bağlantısı kapandı"))??;
        match msg {
            Message::Text(t) => {
                let v: RelayServerMsg = serde_json::from_str(&t).context("relay mesajı")?;
                return Ok(v);
            }
            Message::Ping(_) => continue,
            Message::Close(_) => bail!("relay kapattı"),
            _ => continue,
        }
    }
}

/// Tam yerel zincir: relay + operator + agent, N ping.
async fn selftest(pings: u64) -> Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    drop(listener);
    tokio::spawn(async move {
        let _ = ut_relay::run(addr, Duration::from_secs(120)).await;
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let relay = format!("ws://{addr}/ws");

    let (code_tx, code_rx) = tokio::sync::oneshot::channel::<String>();
    let op = tokio::spawn(operator_session(
        Opts {
            relay: relay.clone(),
            code: None,
            pings,
            name: "operator-selftest".into(),
            dpdu_listen: None,
            dpdu_connect: None,
            vendor: None,
            helper: None,
            passthru: None,
            doip_listen: None,
            doip_target: None,
            resume: None,
            once: false,
            gui: false,
        },
        Some(code_tx),
        print_sink(),
    ));

    let code = tokio::time::timeout(Duration::from_secs(15), code_rx)
        .await
        .context("operator pairing kodu üretmedi")?
        .context("kod kanalı kapandı")?;
    println!("selftest: kod alındı");

    let ag = tokio::spawn(agent_session(Opts {
        relay,
        code: Some(code),
        pings,
        name: "agent-selftest".into(),
        dpdu_listen: None,
        dpdu_connect: None,
        vendor: None,
        helper: None,
        passthru: None,
        doip_listen: None,
        doip_target: None,
        resume: None,
        once: false,
        gui: false,
    }, print_sink()));

    let (op_res, ag_res) = tokio::join!(op, ag);
    let served = ag_res??;
    let delivered = op_res??;
    println!("selftest: operator {delivered} pong aldı, agent {served} istek sundu");
    if delivered != pings || served != pings {
        bail!("selftest başarısız: {delivered}/{served} != {pings}");
    }
    Ok(())
}


// ---------------------------------------------------------------------------
// Uzak D-PDU: yerel proxy soketi -> güvenli tünel -> ajan
// ---------------------------------------------------------------------------


/// Ajan envanterini tek satırlık okunur özete çevirir.
fn format_caps(c: &ut_protocol::AgentCaps) -> String {
    let pdu = if c.pdu.is_empty() {
        "D-PDU yok".to_string()
    } else {
        c.pdu
            .iter()
            .map(|p| {
                format!(
                    "{} [{}{}]",
                    p.name,
                    p.bitness,
                    if p.loadable { "" } else { " · x86 helper ile" }
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let j = if c.j2534.is_empty() {
        "J2534 yok".to_string()
    } else {
        c.j2534.join(", ")
    };
    format!(
        "araç tarafı: {} · {pdu} · {j}{}",
        c.os,
        c.doip_target
            .as_deref()
            .map(|t| format!(" · DoIP {t}"))
            .unwrap_or_default()
    )
}

/// Yerel köprüleri açar: D-PDU/J2534 soketi (`UTR1`/`UTJ1`) ve/veya DoIP soketi
/// (ISO 13400-2). Her istek tünelden ajana gider, yanıt geri yazılır.
async fn local_serve<S>(
    framed: &mut FramedStream<S>,
    dpdu_addr: Option<String>,
    doip_addr: Option<String>,
    sink: EventSink,
) -> Result<()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    enum Wire {
        Dpdu(Vec<u8>),
        J2534(Vec<u8>),
        Doip(Vec<u8>),
    }
    type Req = (Wire, tokio::sync::oneshot::Sender<Vec<u8>>);

    let (req_tx, mut req_rx) = tokio::sync::mpsc::channel::<Req>(16);
    let mut threads = Vec::new();

    if let Some(addr) = dpdu_addr {
        let tx = req_tx.clone();
        let _sink = sink.clone();
        threads.push(tokio::task::spawn_blocking(move || -> Result<()> {
            use ut_dpdu_api::local;
            let listener = std::net::TcpListener::bind(&addr)?;
            println!("D-PDU/J2534 yerel dinleme: {addr}");
            loop {
                let (mut sock, peer) = listener.accept()?;
                println!("yerel proxy bağlandı: {peer}");
                loop {
                    let body = match local::read_raw(&mut sock) {
                        Ok(b) => b,
                        Err(_) => break,
                    };
                    let req = if body.starts_with(b"UTJ1") {
                        Wire::J2534(body)
                    } else {
                        Wire::Dpdu(body)
                    };
                    let (rtx, rrx) = tokio::sync::oneshot::channel();
                    if tx.blocking_send((req, rtx)).is_err() {
                        return Ok(());
                    }
                    match rrx.blocking_recv() {
                        Ok(reply) => local::write_raw(&mut sock, &reply)?,
                        Err(_) => break,
                    }
                }
            }
        }));
    }

    if let Some(addr) = doip_addr {
        let tx = req_tx.clone();
        let _sink = sink.clone();
        threads.push(tokio::task::spawn_blocking(move || -> Result<()> {
            use std::io::{Read, Write};
            let listener = std::net::TcpListener::bind(&addr)?;
            println!("DoIP varlığı dinleme: {addr} (ISO 13400-2)");
            for conn in listener.incoming() {
                let mut sock = match conn {
                    Ok(s) => s,
                    Err(_) => continue,
                };
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let _ = sock.set_nodelay(true);
                    loop {
                        let mut head = [0u8; ut_doip::HEADER_LEN];
                        if sock.read_exact(&mut head).is_err() {
                            return;
                        }
                        let len = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
                        if len > ut_doip::MAX_PAYLOAD {
                            return;
                        }
                        let mut body = vec![0u8; len];
                        if len > 0 && sock.read_exact(&mut body).is_err() {
                            return;
                        }
                        let mut raw = head.to_vec();
                        raw.extend_from_slice(&body);
                        let frame = match ut_doip::Frame::decode(&raw) {
                            Ok((f, _)) => f,
                            Err(e) => {
                                eprintln!("DoIP çerçeve hatası: {e}");
                                return;
                            }
                        };
                        if let Some(resp) = doip_local_reply(&frame) {
                            if let Ok(bytes) = resp.encode() {
                                if sock.write_all(&bytes).is_err() {
                                    return;
                                }
                            }
                            continue;
                        }
                        let (rtx, rrx) = tokio::sync::oneshot::channel();
                        if tx.blocking_send((Wire::Doip(raw), rtx)).is_err() {
                            return;
                        }
                        match rrx.blocking_recv() {
                            Ok(reply) if !reply.is_empty() => {
                                if sock.write_all(&reply).is_err() {
                                    return;
                                }
                            }
                            Ok(_) => {
                                if let Ok(n) =
                                    doip_nack(&frame, ut_doip::nack::TARGET_UNREACHABLE).encode()
                                {
                                    let _ = sock.write_all(&n);
                                }
                            }
                            Err(_) => return,
                        }
                    }
                });
            }
            Ok(())
        }));
    }

    // Boşta kalp atışı: 2 s'de bir ping → GUI'de RTT grafiği canlı kalır,
    // bağlantı sessizce ölmüşse ilk hatada döngü kırılır.
    let mut hb = tokio::time::interval(Duration::from_secs(2));
    hb.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    hb.tick().await;
    loop {
        let wire = tokio::select! {
            maybe = req_rx.recv() => match maybe {
                Some((w, rtx)) => (w, rtx),
                None => break,
            },
            _ = hb.tick() => {
                let t0 = Instant::now();
                if framed.send(&AppMsg::Ping { nonce: 0 }).await.is_err() {
                    break;
                }
                // Yanıt beklerken gelen **her** mesaj işlenir; envanter burada kaybolmamalı.
                let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
                loop {
                    match tokio::time::timeout_at(deadline, framed.recv()).await {
                        Ok(Ok(AppMsg::Pong { .. })) => {
                            sink(OperatorEvent::Rtt(t0.elapsed().as_secs_f64() * 1000.0));
                            break;
                        }
                        Ok(Ok(AppMsg::Caps { caps })) => {
                            sink(OperatorEvent::Log(format_caps(&caps)));
                            sink(OperatorEvent::Caps(caps));
                        }
                        Ok(Ok(AppMsg::Error { message })) => {
                            sink(OperatorEvent::State(format!("peer kapandı: {message}")));
                            break;
                        }
                        Ok(Ok(_)) => {}
                        Ok(Err(_)) | Err(_) => break,
                    }
                }
                continue;
            }
        };
        let (wire, rtx) = wire;
        match wire {
            Wire::Dpdu(bytes) => {
                let req = ut_dpdu_api::decode(&bytes)?;
                sink(OperatorEvent::Log(format!("D-PDU isteği: {:?}", req.payload)));
                framed
                    .send(&AppMsg::RpcCall {
                        session_id: req.session_id,
                        request_id: req.request_id,
                        rpc_hex: ut_protocol::hex_encode(&bytes),
                    })
                    .await?;
                let reply = loop {
                    match tokio::time::timeout(Duration::from_secs(30), framed.recv()).await {
                        Ok(Ok(AppMsg::RpcReply { request_id, rpc_hex, .. }))
                            if request_id == req.request_id =>
                        {
                            break ut_protocol::hex_decode(&rpc_hex)
                                .ok_or_else(|| anyhow!("RPC hex çözülemedi"))?;
                        }
                        Ok(Ok(AppMsg::Caps { caps })) => {
                            sink(OperatorEvent::Log(format_caps(&caps)));
                            sink(OperatorEvent::Caps(caps));
                            continue;
                        }
                        Ok(Ok(AppMsg::Error { message })) => bail!("ajan hatası: {message}"),
                        Ok(Ok(_)) => continue,
                        Ok(Err(e)) => bail!("kanal hatası: {e}"),
                        Err(_) => bail!("D-PDU yanıtı zaman aşımı"),
                    }
                };
                let _ = rtx.send(reply);
            }
            Wire::J2534(bytes) => {
                let env =
                    ut_dpdu_api::j2534::decode(&bytes).map_err(|e| anyhow!("J2534 zarfı: {e}"))?;
                sink(OperatorEvent::Log(format!("J2534 isteği: {:?}", env.payload)));
                framed
                    .send(&AppMsg::J2534Call {
                        session_id: env.session_id,
                        request_id: env.request_id,
                        rpc_hex: ut_protocol::hex_encode(&bytes),
                    })
                    .await?;
                let reply = loop {
                    match tokio::time::timeout(Duration::from_secs(30), framed.recv()).await {
                        Ok(Ok(AppMsg::J2534Reply { request_id, rpc_hex, .. }))
                            if request_id == env.request_id =>
                        {
                            break ut_protocol::hex_decode(&rpc_hex)
                                .ok_or_else(|| anyhow!("J2534 hex çözülemedi"))?;
                        }
                        Ok(Ok(AppMsg::Caps { caps })) => {
                            sink(OperatorEvent::Log(format_caps(&caps)));
                            sink(OperatorEvent::Caps(caps));
                            continue;
                        }
                        Ok(Ok(AppMsg::Error { message })) => bail!("ajan hatası: {message}"),
                        Ok(Ok(_)) => continue,
                        Ok(Err(e)) => bail!("kanal hatası: {e}"),
                        Err(_) => bail!("J2534 yanıtı zaman aşımı"),
                    }
                };
                let _ = rtx.send(reply);
            }
            Wire::Doip(bytes) => {
                let (frame, _) =
                    ut_doip::Frame::decode(&bytes).map_err(|e| anyhow!("DoIP çerçevesi: {e}"))?;
                sink(OperatorEvent::Log(format!(
                    "DoIP isteği: tip=0x{:04X} {} bayt",
                    frame.payload_type,
                    frame.payload.len()
                )));
                let request_id = next_doip_id();
                framed
                    .send(&AppMsg::DoipFrame {
                        request_id,
                        frame_hex: ut_protocol::hex_encode(&bytes),
                    })
                    .await?;
                let reply = loop {
                    match tokio::time::timeout(Duration::from_secs(30), framed.recv()).await {
                        Ok(Ok(AppMsg::DoipFrame { request_id: rid, frame_hex }))
                            if rid == request_id =>
                        {
                            break ut_protocol::hex_decode(&frame_hex)
                                .ok_or_else(|| anyhow!("DoIP hex çözülemedi"))?;
                        }
                        Ok(Ok(AppMsg::Caps { caps })) => {
                            sink(OperatorEvent::Log(format_caps(&caps)));
                            sink(OperatorEvent::Caps(caps));
                            continue;
                        }
                        Ok(Ok(AppMsg::Error { message })) => bail!("ajan hatası: {message}"),
                        Ok(Ok(_)) => continue,
                        Ok(Err(e)) => bail!("kanal hatası: {e}"),
                        Err(_) => bail!("DoIP yanıtı zaman aşımı"),
                    }
                };
                let _ = rtx.send(reply);
            }
        }
    }

    for t in threads {
        let _ = t.await;
    }
    Ok(())
}

static DOIP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_doip_id() -> u64 {
    DOIP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Varlık katmanı çağrıları (yönlendirme aktivasyonu, canlılık, durum) yerelde yanıtlanır.
fn doip_local_reply(frame: &ut_doip::Frame) -> Option<ut_doip::Frame> {
    use ut_doip::{pt, ra};
    match frame.payload_type {
        pt::ROUTING_ACTIVATION_REQUEST => {
            let req = ut_doip::RoutingActivationRequest::decode(&frame.payload).ok()?;
            let resp = ut_doip::RoutingActivationResponse {
                tester_address: req.source_address,
                entity_address: 0x0E80,
                response_code: if req.activation_type == 0x00 || req.activation_type == 0xE0 {
                    ra::SUCCESS
                } else {
                    ra::UNSUPPORTED_ACTIVATION_TYPE
                },
                iso_reserved: 0,
                oem: None,
            };
            Some(ut_doip::Frame::new(pt::ROUTING_ACTIVATION_RESPONSE, resp.encode()))
        }
        pt::ALIVE_CHECK_REQUEST => Some(ut_doip::Frame::new(pt::ALIVE_CHECK_RESPONSE, Vec::new())),
        pt::ENTITY_STATUS_REQUEST => Some(ut_doip::Frame::new(
            pt::ENTITY_STATUS_RESPONSE,
            vec![0x02, 0x00, 0x00, 0x00, 0x00, 0x00],
        )),
        _ => None,
    }
}

/// Tanı mesajına "hedefe ulaşılamıyor" olumsuz onayı üretir.
fn doip_nack(frame: &ut_doip::Frame, code: u8) -> ut_doip::Frame {
    use ut_doip::pt;
    let (src, tgt) = ut_doip::DiagMessage::decode(&frame.payload)
        .map(|m| (m.source_address, m.target_address))
        .unwrap_or((0x0E00, 0xE400));
    let ack = ut_doip::DiagAck { source_address: tgt, target_address: src, code };
    ut_doip::Frame::new(pt::DIAGNOSTIC_NACK, ack.encode())
}


/// J2534 zarfını ajan tarafında yanıtlar.
fn j2534_reply(rpc_hex: &str, passthru: Option<&ut_agent::PassThruApi>) -> Result<String> {
    use ut_dpdu_api::j2534::{self, err, J2534Reply, J2534ReplyEnvelope};
    let bytes = ut_protocol::hex_decode(rpc_hex).ok_or_else(|| anyhow!("J2534 hex çözülemedi"))?;
    let env = j2534::decode(&bytes).map_err(|e| anyhow!("J2534 zarfı: {e}"))?;
    let payload = match passthru {
        Some(api) => ut_agent::passthru::dispatch(api, &env),
        None => J2534Reply::Error {
            code: err::ERR_DEVICE_NOT_CONNECTED,
            message: "ajan: PassThru DLL yüklü değil (--passthru)".into(),
        },
    };
    let out = J2534ReplyEnvelope {
        session_id: env.session_id,
        request_id: env.request_id,
        payload,
    };
    let raw = j2534::encode_reply(&out).map_err(|e| anyhow!("J2534 kodek: {e}"))?;
    Ok(ut_protocol::hex_encode(&raw))
}

/// Ajan tarafı: gelen RPC zarfını yanıtlar (şimdilik kimlik/keşif düzeyi).
fn dpdu_agent_reply(
    rpc_hex: &str,
    vendor: Option<&ut_agent::VendorApi>,
    mut helper: Option<&mut ut_agent::HelperClient>,
) -> Result<String> {
    use ut_dpdu_api::*;
    let bytes = ut_protocol::hex_decode(rpc_hex).ok_or_else(|| anyhow!("RPC hex çözülemedi"))?;
    let env = decode(&bytes)?;

    if let Some(h) = helper.as_mut() {
        // 32-bit vendor: x86 helper süreci üzerinden
        let reply = h.call(&env)?;
        return Ok(ut_protocol::hex_encode(&ut_dpdu_api::encode_reply(&reply)?));
    }

    if let Some(api) = vendor {
        let reply = ut_agent::dispatch(api, &env);
        let out = RpcReplyEnvelope {
            session_id: env.session_id,
            request_id: env.request_id,
            payload: reply,
        };
        return Ok(ut_protocol::hex_encode(&encode_reply(&out)?));
    }

    let reply = match &env.payload {
        RpcCall::Construct { .. }
        | RpcCall::Destruct
        | RpcCall::GetTimestamp
        | RpcCall::ModuleConnect { .. }
        | RpcCall::ModuleDisconnect { .. }
        | RpcCall::CreateComLogicalLink { .. }
        | RpcCall::DestroyComLogicalLink { .. }
        | RpcCall::Connect { .. }
        | RpcCall::Disconnect { .. }
        | RpcCall::StartComPrimitive { .. }
        | RpcCall::CancelComPrimitive { .. }
        | RpcCall::RegisterEventCallback { .. }
        | RpcCall::LockResource { .. }
        | RpcCall::UnlockResource { .. }
        | RpcCall::SetComParam { .. }
        | RpcCall::SetUniqueRespIdTable { .. }
        | RpcCall::DestroyItem { .. } => RpcReply::Ok,
        RpcCall::GetStatus { .. } => RpcReply::Status { status: 0 },
        RpcCall::GetEventItem { .. } => RpcReply::Events { events: Vec::new() },
        RpcCall::GetComParam { names, .. } => RpcReply::ComParams {
            params: names
                .iter()
                .map(|n| ComParamResult {
                    name: n.clone(),
                    com_param_id: 0x101,
                    data_type: 0x105,
                    com_param_class: 3,
                    value: Some(ParamValue::I32 { value: 0x7E0 }),
                    status: 0,
                })
                .collect(),
        },
        RpcCall::GetObjectId { name, .. } => RpcReply::ObjectId {
            data: ObjectIdResult { name: name.clone(), object_id: Some(0x101), status: 0 },
        },
        RpcCall::GetUniqueRespIdTable { .. } => {
            RpcReply::UniqueRespIdTable { entries: Vec::new() }
        }
        RpcCall::IoCtl { io, .. } => RpcReply::IoData {
            // READ_VBATT benzeri IOCTL'lerde örnek telemetri dön (mV, little-endian i32).
            data: match io.ioctl_id {
                5 | 6 => 12_450i32.to_le_bytes().to_vec(),
                _ => Vec::new(),
            },
        },
        RpcCall::GetConflictingResources { .. } => RpcReply::Conflicts { conflicts: Vec::new() },
        RpcCall::GetVersion => RpcReply::Version {
            data: VersionData {
                hardware_version: "uzak-tuner-ajan".into(),
                firmware_version: env!("CARGO_PKG_VERSION").into(),
                serial_number: "UT-AGENT-1".into(),
                hardware_serial: "HW-1".into(),
                standard_version: "ISO 22900-2".into(),
                mvci_part1: "1.0".into(),
                mvci_part2: "2.2.0".into(),
            },
        },
        RpcCall::GetModuleIds => RpcReply::ModuleIds { ids: vec![1] },
        RpcCall::GetResourceIds { module, .. } => RpcReply::ResourceIds {
            data: ResourceIds { ids: vec![module * 77, module * 78] },
        },
        RpcCall::GetResourceStatus { resource_id } => RpcReply::ResourceStatus {
            data: ResourceStatus { resource_id: *resource_id, status: 0, vci_free: true },
        },
        RpcCall::Telemetry => RpcReply::Telemetry {
            sample: TelemetrySample { vbatt_mv: 12_450, ignition_on: true, sampled_ms: 0 },
        },
        RpcCall::DoipIdentify { .. } => RpcReply::DoipVehicles { vehicles: vec![] },
        other => RpcReply::Error {
            code: 0x61, // PDU_ERR_VALUE_NOT_SUPPORTED
            message: format!("ajan: {other:?} henüz bağlı değil"),
        },
    };
    let out = RpcReplyEnvelope { session_id: env.session_id, request_id: env.request_id, payload: reply };
    Ok(ut_protocol::hex_encode(&encode_reply(&out)?))
}






// ---------------------------------------------------------------------------
// net-adapter: Wintun sanal DoIP adaptörü (Virtual DoIP Network Adapter modu)
// ---------------------------------------------------------------------------

/// Sanal adaptör modu. Varsayılan davranış **sürücü kurmaz**: yalnız durumu ve planı raporlar.
fn net_adapter_cmd(args: &[String]) -> Result<()> {
    let mut dll: Option<String> = None;
    let mut name = "UzakTuner DoIP".to_string();
    let mut ip = "169.254.10.1".to_string();
    let mut run = false;
    let mut allow_driver = false;
    let mut them = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dll" => dll = it.next().cloned(),
            "--name" => {
                if let Some(v) = it.next() {
                    name = v.clone();
                }
            }
            "--ip" => {
                if let Some(v) = it.next() {
                    ip = v.clone();
                }
            }
            "--run" => run = true,
            "--allow-driver-install" => allow_driver = true,
            "--selftest" => them = true,
            _ => {}
        }
    }

    println!("== Sanal DoIP ağ adaptörü (Wintun {}) ==", ut_l2net::wintun::WINTUN_VERSION);
    println!("adaptör adı : {name}");
    println!("sanal IP    : {ip}/16 (test cihazı bu adresi DoIP varlığı sanar)");
    println!("köprülenen  : UDP/13400 (DoIP) — ARP, ICMP echo, IPv4 başlığı yerelde");
    println!("köprülenmez : TCP/13400 (sanal adaptörde tam TCP yığını yok; Direct DoIP modunu kullanın)");

    if them {
        // Sürücü olmadan boru hattını göster: tester → DoIP UDP → tünel → yanıt → çerçeve
        use ut_l2net::*;
        use std::net::Ipv4Addr;
        let mut v = VirtualAdapter::new();
        let peer = Ipv4Addr::new(169, 254, 10, 2);
        let udp = vec![0x02, 0xFD, 0x80, 0x01, 0x00, 0x00, 0x00, 0x07, 0x0E, 0x00, 0xE4, 0x00, 0x22, 0xF1, 0x90];
        let frame = v.wrap_udp(peer, 50000, DOIP_UDP_PORT, &udp, Some([0x11, 0x22, 0x33, 0x44, 0x55, 0x66]));
        // gelen çerçeveyi geri sar (test cihazı yönü)
        let back = Ethernet::decode(&frame).unwrap();
        let ipv4 = Ipv4::decode(&back.payload).unwrap();
        let udp_in = Udp::decode(&ipv4.payload).unwrap();
        let fake_in = Ethernet {
            dst: v.mac,
            src: [0x11, 0x22, 0x33, 0x44, 0x55, 0x66],
            ethertype: ETHERTYPE_IPV4,
            payload: Ipv4 {
                src: peer,
                dst: v.ip,
                protocol: IPPROTO_UDP,
                ttl: 64,
                identification: 1,
                payload: Udp {
                    src_port: udp_in.src_port,
                    dst_port: DOIP_UDP_PORT,
                    payload: udp_in.payload.clone(),
                }
                .encode_with_pub(peer, v.ip),
            }
            .encode(),
        }
        .encode();
        println!("\n--- çevrimdışı boru hattı (sürücü gerekmez) ---");
        println!("gelen çerçeve : {} bayt", fake_in.len());
        match v.handle(&fake_in) {
            Inbound::Doip { src_port, dst_port, payload, .. } => {
                println!(
                    "ayrıştırıldı  : UDP {src_port}→{dst_port}, {} bayt DoIP ({})",
                    payload.len(),
                    payload.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
                );
            }
            other => println!("ayrıştırma   : {other:?}"),
        }
        let reply = vec![0x02, 0xFD, 0x80, 0x01, 0x00, 0x00, 0x00, 0x13, 0xE4, 0x00, 0x0E, 0x00, 0x62, 0xF1, 0x90];
        let out = v.wrap_udp(peer, DOIP_UDP_PORT, 50000, &reply, None);
        println!("yanıt çerçevesi: {} bayt (Ethernet+IPv4+UDP+DoIP)", out.len());
        let parsed = Ipv4::decode(&Ethernet::decode(&out).unwrap().payload).unwrap();
        println!("yanıt hedefi  : {} · protokol={}", parsed.dst, parsed.protocol);
        println!("\n--- selftest TAMAM (adaptör sürücüsü kullanılmadı) ---");
        return Ok(());
    }

    #[cfg(windows)]
    {
        let candidates = match &dll {
            Some(p) => vec![std::path::PathBuf::from(p)],
            None => ut_l2net::wintun::search_paths(None),
        };
        let mut loaded = None;
        for c in &candidates {
            if c.exists() {
                match ut_l2net::wintun::WintunApi::load(c) {
                    Ok(api) => {
                        println!("\nwintun.dll   : {}", c.display());
                        let missing = api.missing();
                        if missing.is_empty() {
                            println!("işlevler     : tam (create/open/start/receive/send)");
                        } else {
                            println!("eksik işlev  : {}", missing.join(", "));
                        }
                        match api.driver_version() {
                            Some(v) => println!("sürücü sürümü: {v} (kurulu)"),
                            None => println!("sürücü sürümü: kurulu değil (ilk CreateAdapter kurar)"),
                        }
                        loaded = Some((c.clone(), api));
                        break;
                    }
                    Err(e) => println!("wintun.dll   : yüklenemedi — {e}"),
                }
            }
        }
        if loaded.is_none() {
            println!("\nwintun.dll   : bulunamadı");
            println!("aranan yerler:");
            for c in &candidates {
                println!("  - {}", c.display());
            }
        }

        if run {
            println!("\n--- gerçek mod ---");
            if !allow_driver {
                println!("REDDEDİLDİ: bu makinede çekirdek sürücü kurulmaz (proje kuralı).");
                println!("`WintunCreateAdapter` ilk çağrıda Wintun çekirdek sürücüsünü kurar;");
                println!("gerçek çalıştırma için `--allow-driver-install` (yönetici) gerekir.");
                return Ok(());
            }
            let Some((_, api)) = loaded else {
                bail!("wintun.dll yok — gerçek mod başlatılamaz");
            };
            let adapter = api.create_adapter(&name)?;
            let luid = api.adapter_luid(adapter).unwrap_or(0);
            let session = api.start_session(adapter, 0x40_000)?;
            println!("adaptör oluşturuldu: {name} (LUID=0x{luid:016X}) · oturum hazır");
            println!("IP yapılandırması gerekli: netsh interface ip set address name=\"{name}\" static {ip} 255.255.0.0");
            api.end_session(session);
            api.close_adapter(adapter);
            println!("mod kapandı");
        } else {
            println!("\n(kuru çalıştırma) gerçek mod için: --run [--allow-driver-install]");
        }
    }
    #[cfg(not(windows))]
    {
        println!("\nWintun yalnız Windows'ta kullanılabilir.");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// DoIP yardımcıları: sahte varlık (araç tarafı) ve sınama istemcisi
// ---------------------------------------------------------------------------

/// Araçtaki DoIP geçidini taklit eder: yönlendirme aktivasyonu, canlılık kontrolü,
/// araç kimliği ve UDS tanı mesajlarına yanıt verir.
async fn fake_doip(listen: &str, vin: &str) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use ut_doip::{pt, ra};
    let listener = tokio::net::TcpListener::bind(listen).await?;
    println!("sahte DoIP varlığı: {listen} · VIN={vin} · mantıksal adres=0x0E80");
    loop {
        let (mut sock, peer) = listener.accept().await?;
        println!("DoIP istemcisi: {peer}");
        let vin = vin.to_string();
        tokio::spawn(async move {
            let mut head = [0u8; ut_doip::HEADER_LEN];
            loop {
                if sock.read_exact(&mut head).await.is_err() {
                    return;
                }
                let len = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
                let mut body = vec![0u8; len];
                if len > 0 && sock.read_exact(&mut body).await.is_err() {
                    return;
                }
                let mut raw = head.to_vec();
                raw.extend_from_slice(&body);
                let Ok((frame, _)) = ut_doip::Frame::decode(&raw) else { return };
                let out: Option<ut_doip::Frame> = match frame.payload_type {
                    pt::ROUTING_ACTIVATION_REQUEST => {
                        let req = ut_doip::RoutingActivationRequest::decode(&frame.payload).ok();
                        let tester = req.map(|r| r.source_address).unwrap_or(0x0E00);
                        Some(ut_doip::Frame::new(
                            pt::ROUTING_ACTIVATION_RESPONSE,
                            ut_doip::RoutingActivationResponse {
                                tester_address: tester,
                                entity_address: 0x0E80,
                                response_code: ra::SUCCESS,
                                iso_reserved: 0,
                                oem: None,
                            }
                            .encode(),
                        ))
                    }
                    pt::ALIVE_CHECK_REQUEST => {
                        Some(ut_doip::Frame::new(pt::ALIVE_CHECK_RESPONSE, Vec::new()))
                    }
                    pt::VEHICLE_ID_REQUEST => Some(ut_doip::Frame::new(
                        pt::VEHICLE_ID_RESPONSE,
                        ut_doip::vehicle_identification(
                            &vin,
                            0x0E80,
                            [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
                            [0x00, 0x11, 0x22, 0x33, 0x44, 0x55],
                            0x00,
                            0x00,
                        ),
                    )),
                    pt::DIAGNOSTIC_MESSAGE => {
                        let Ok(msg) = ut_doip::DiagMessage::decode(&frame.payload) else {
                            return;
                        };
                        let uds = &msg.user_data;
                        let resp: Vec<u8> = if uds.as_slice() == [0x22, 0xF1, 0x90] {
                            let mut v = vec![0x62, 0xF1, 0x90];
                            v.extend_from_slice(vin.as_bytes());
                            v
                        } else if uds.first() == Some(&0x3E) {
                            vec![0x7E, 0x00]
                        } else if uds.first() == Some(&0x10) {
                            vec![0x50, 0x03, 0x00, 0x32, 0x01, 0xF4]
                        } else {
                            vec![0x7F, *uds.first().unwrap_or(&0), 0x11]
                        };
                        let reply = ut_doip::DiagMessage {
                            source_address: msg.target_address,
                            target_address: msg.source_address,
                            user_data: resp,
                        };
                        Some(ut_doip::Frame::new(pt::DIAGNOSTIC_MESSAGE, reply.encode()))
                    }
                    _ => None,
                };
                if let Some(f) = out {
                    if let Ok(bytes) = f.encode() {
                        if sock.write_all(&bytes).await.is_err() {
                            return;
                        }
                    }
                }
            }
        });
    }
}

/// Bir DoIP çerçevesi okur (başlık + yük, ham bayt olarak).
async fn read_doip_frame(sock: &mut tokio::net::TcpStream) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let mut head = [0u8; ut_doip::HEADER_LEN];
    sock.read_exact(&mut head).await?;
    let len = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if len > ut_doip::MAX_PAYLOAD {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "yük çok büyük"));
    }
    let mut body = vec![0u8; len];
    if len > 0 {
        sock.read_exact(&mut body).await?;
    }
    let mut raw = head.to_vec();
    raw.extend_from_slice(&body);
    Ok(raw)
}

/// DoIP sınama istemcisi: yönlendirme aktivasyonu + tek UDS isteği.
async fn doip_client(addr: &str, uds_hex: &str) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    use ut_doip::pt;
    let uds = ut_protocol::hex_decode(uds_hex).ok_or_else(|| anyhow!("--uds hex çözülemedi"))?;
    let mut sock = tokio::net::TcpStream::connect(addr)
        .await
        .with_context(|| format!("DoIP varlığına bağlanılamadı: {addr}"))?;

    let ra = ut_doip::RoutingActivationRequest {
        source_address: 0x0E00,
        activation_type: 0x00,
        iso_reserved: 0,
        oem: None,
    };
    let f = ut_doip::Frame::new(
        pt::ROUTING_ACTIVATION_REQUEST,
        ra.encode(),
    );
    sock.write_all(&f.encode()?).await?;

    let raw = read_doip_frame(&mut sock).await?;
    let (reply, _) = ut_doip::Frame::decode(&raw)?;
    let ra_resp = ut_doip::RoutingActivationResponse::decode(&reply.payload)?;
    println!(
        "yönlendirme aktivasyonu: kod=0x{:02X} tester=0x{:04X} varlık=0x{:04X}",
        ra_resp.response_code, ra_resp.tester_address, ra_resp.entity_address
    );
    if ra_resp.response_code != ut_doip::ra::SUCCESS {
        bail!("yönlendirme aktivasyonu reddedildi (0x{:02X})", ra_resp.response_code);
    }

    let msg = ut_doip::DiagMessage {
        source_address: 0x0E00,
        target_address: 0xE400,
        user_data: uds.clone(),
    };
    let f = ut_doip::Frame::new(pt::DIAGNOSTIC_MESSAGE, msg.encode());
    sock.write_all(&f.encode()?).await?;

    for _ in 0..4 {
        let raw = read_doip_frame(&mut sock).await?;
        let (frame, _) = ut_doip::Frame::decode(&raw)?;
        match frame.payload_type {
            pt::DIAGNOSTIC_NACK => {
                let n = ut_doip::DiagAck::decode(&frame.payload)?;
                bail!("tanı mesajı reddedildi (nack 0x{:02X})", n.code);
            }
            pt::DIAGNOSTIC_MESSAGE => {
                let m = ut_doip::DiagMessage::decode(&frame.payload)?;
                let hex: Vec<String> = m.user_data.iter().map(|b| format!("{b:02X}")).collect();
                let ascii: String = m
                    .user_data
                    .iter()
                    .map(|b| if (32..127).contains(b) { *b as char } else { '.' })
                    .collect();
                println!(
                    "tanı yanıtı: 0x{:04X}→0x{:04X} {} bayt: {}",
                    m.source_address,
                    m.target_address,
                    m.user_data.len(),
                    hex.join(" ")
                );
                println!("ASCII: {ascii}");
                return Ok(());
            }
            _ => continue,
        }
    }
    bail!("tanı yanıtı gelmedi")
}

// ---------------------------------------------------------------------------
// vendor-probe: bir D-PDU DLL'ini doğrudan sına (gerçek donanım/firmware testi)
// ---------------------------------------------------------------------------

/// `obj-probe`: PDUGetObjectId davranışını sıra/argüman varyantlarıyla sınar.
fn obj_probe(args: &[String]) -> Result<()> {
    use ut_dpdu_api::*;
    let mut dll: Option<String> = None;
    let mut helper: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dll" => dll = it.next().cloned(),
            "--helper" => helper = it.next().cloned(),
            _ => {}
        }
    }
    let dll = dll.ok_or_else(|| anyhow!("--dll gerekli"))?;
    let path = std::path::Path::new(&dll);
    let bit = ut_agent::bitness(path);
    println!("DLL: {dll}\nbitlik: {:?}", bit.map(|b| b.label()));
    let env = |call: RpcCall| RpcEnvelope { session_id: 1, request_id: 1, payload: call };

    let same_bitness = bit.map(|b| b.host()).unwrap_or(false);
    let mut run = |api: &ut_agent::VendorApi, call: RpcCall| {
        let reply = ut_agent::dispatch(api, &env(call.clone()));
        println!("{:?} -> {:?}", call, reply);
    };

    if same_bitness {
        let api = ut_agent::VendorApi::load(path)?;
        run(&api, RpcCall::Construct { module_setup: String::new() });
        for name in ["ISO_11898_2_DWCAN", "ISO_11898_3_DWFTCAN", "IEEE_802_3"] {
            run(&api, RpcCall::GetObjectId { table: "bustype".into(), name: name.into() });
        }
        for name in ["ISO_15765_3_on_ISO_15765_2", "ISO_11898_RAW", "ISO_OBD_on_ISO_15765_4"] {
            run(&api, RpcCall::GetObjectId { table: "protocol".into(), name: name.into() });
        }
        run(&api, RpcCall::GetObjectId { table: "cp".into(), name: "CP_CanPhysReqId".into() });
        run(&api, RpcCall::GetObjectId { table: "pintype".into(), name: "HI".into() });
        println!("--- ModuleConnect sonrası tekrar ---");
        run(&api, RpcCall::GetModuleIds);
        run(&api, RpcCall::ModuleConnect { module: 1 });
        run(&api, RpcCall::GetObjectId { table: "bustype".into(), name: "ISO_11898_2_DWCAN".into() });
        run(&api, RpcCall::GetObjectId { table: "protocol".into(), name: "ISO_15765_3_on_ISO_15765_2".into() });
    } else {
        let helper_exe = helper.ok_or_else(|| anyhow!("bitlik uyuşmuyor: --helper gerekli"))?;
        let mut h = ut_agent::HelperClient::spawn(std::path::Path::new(&helper_exe), path)?;
        let mut seq: Vec<RpcCall> = vec![RpcCall::Construct { module_setup: String::new() }];
        for name in ["ISO_11898_2_DWCAN", "ISO_11898_3_DWFTCAN", "IEEE_802_3"] {
            seq.push(RpcCall::GetObjectId { table: "bustype".into(), name: name.into() });
        }
        for name in ["ISO_15765_3_on_ISO_15765_2", "ISO_11898_RAW", "ISO_OBD_on_ISO_15765_4"] {
            seq.push(RpcCall::GetObjectId { table: "protocol".into(), name: name.into() });
        }
        seq.push(RpcCall::GetObjectId { table: "cp".into(), name: "CP_CanPhysReqId".into() });
        for (i, call) in seq.into_iter().enumerate() {
            let mut e = env(call.clone());
            e.request_id = i as u64 + 1;
            match h.call(&e) {
                Ok(reply) => println!("{:?} -> {:?}", call, reply),
                Err(err) => {
                    println!("{:?} -> helper HATA: {err}", call);
                    break;
                }
            }
        }
        println!("--- ModuleConnect sonrası tekrar ---");
        for call in [RpcCall::GetModuleIds, RpcCall::ModuleConnect { module: 1 }] {
            match h.call(&env(call.clone())) {
                Ok(reply) => println!("{:?} -> {:?}", call, reply),
                Err(err) => println!("{:?} -> helper HATA: {err}", call),
            }
        }
        for call in [
            RpcCall::GetObjectId { table: "bustype".into(), name: "ISO_11898_2_DWCAN".into() },
            RpcCall::GetObjectId { table: "protocol".into(), name: "ISO_15765_3_on_ISO_15765_2".into() },
        ] {
            match h.call(&env(call.clone())) {
                Ok(reply) => println!("{:?} -> {:?}", call, reply),
                Err(err) => println!("{:?} -> helper HATA: {err}", call),
            }
        }
    }
    Ok(())
}

fn vendor_probe(args: &[String]) -> Result<()> {
    use ut_dpdu_api::*;
    let mut dll: Option<String> = None;
    let mut helper: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dll" => dll = it.next().cloned(),
            "--helper" => helper = it.next().cloned(),
            _ => {}
        }
    }
    let dll = dll.ok_or_else(|| anyhow!("--dll gerekli"))?;
    let path = std::path::Path::new(&dll);
    let bit = ut_agent::bitness(path);
    println!("DLL: {dll}\nbitlik: {:?}", bit.map(|b| b.label()));

    let env = |call: RpcCall| RpcEnvelope { session_id: 1, request_id: 1, payload: call };

    let same_bitness = bit.map(|b| b.host()).unwrap_or(false);
    if same_bitness {
        let api = ut_agent::VendorApi::load(path)?;
        for call in [
            RpcCall::Construct { module_setup: String::new() },
            RpcCall::GetModuleIds,
            // ODIS sırası: önce modül bağlanır, sonra kaynak listesi istenir.
            RpcCall::ModuleConnect { module: 1 },
            RpcCall::GetResourceIds {
                module: 1,
                bus_type_id: 1,
                protocol_id: 260,
                pins: vec![],
            },
            RpcCall::GetResourceStatus { resource_id: 77 },
            RpcCall::GetVersion,
            RpcCall::GetLastError,
        ] {
            let reply = ut_agent::dispatch(&api, &env(call.clone()));
            println!("{:?} -> {:?}", call, reply);
        }
    } else {
        let helper_exe = helper.ok_or_else(|| anyhow!("bitlik uyuşmuyor: --helper gerekli"))?;
        let mut h = ut_agent::HelperClient::spawn(std::path::Path::new(&helper_exe), path)?;
        for call in [
            RpcCall::Construct { module_setup: String::new() },
            RpcCall::GetModuleIds,
            // ODIS sırası: önce modül bağlanır, sonra kaynak listesi istenir.
            RpcCall::ModuleConnect { module: 1 },
            RpcCall::GetResourceIds {
                module: 1,
                bus_type_id: 1,
                protocol_id: 260,
                pins: vec![],
            },
            RpcCall::GetResourceStatus { resource_id: 77 },
            RpcCall::GetVersion,
            RpcCall::GetLastError,
        ] {
            let mut e = env(call.clone());
            e.request_id += 1;
            let reply = match h.call(&e) {
                Ok(r) => r,
                Err(err) => {
                    println!("{:?} -> helper/vendor hatası: {err}", call);
                    break;
                }
            };
            println!("{:?} -> {:?}", call, reply.payload);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// drivers: D-PDU root XML kurulumu (alias / mask / restore)
// ---------------------------------------------------------------------------

fn default_root_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<MVCI_PDU_API_ROOT MVCI_PART2_STANDARD_VERSION=\"2.2.0\">\n</MVCI_PDU_API_ROOT>\n".to_string()
}

fn drivers_cmd(args: &[String]) -> Result<()> {
    use ut_driver as drv;

    let mut sub = "status".to_string();
    let mut root_xml: Option<String> = None;
    let mut dll: Option<String> = None;
    let mut dry = false;
    let mut targets: Option<Vec<String>> = None;

    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "status" | "install" | "restore" => sub = a.to_string(),
            "--root-xml" => root_xml = it.next().cloned(),
            "--dll" => dll = it.next().cloned(),
            "--dry-run" => dry = true,
            "--targets" => {
                targets = it
                    .next()
                    .map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
            }
            _ => {}
        }
    }

    // Registry görünümlerini göster
    #[cfg(windows)]
    {
        for view in drv::registry::View::all() {
            match drv::registry::root_file(view) {
                Some(p) => println!("registry {}: Root File = {p}", view.label()),
                None => println!("registry {}: Root File yok", view.label()),
            }
        }
        println!("yönetici izni: {}", if drv::registry::is_elevated() { "var" } else { "YOK (install/restore HKLM yazımı için gerekir)" });
    }

    // Proxy DLL yalnız `install` için gerekir; `restore`/`status` DLL olmadan
    // (ör. yalnız geri yükleme paketiyle) çalışabilmeli.
    let dll_path = if sub == "install" {
        match dll.clone() {
            Some(d) => d,
            None => drv::locate_proxy_dll()?.to_string_lossy().into_owned(),
        }
    } else {
        dll.clone().unwrap_or_default()
    };

    // Hedef dosya listesi: verilen root XML veya registry'de kayıtlı olanlar
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    if let Some(r) = &root_xml {
        files.push(std::path::PathBuf::from(r));
    } else {
        #[cfg(windows)]
        for view in drv::registry::View::all() {
            if let Some(p) = drv::registry::root_file(view) {
                let pb = std::path::PathBuf::from(drv::uri_to_path(&p));
                if !files.contains(&pb) {
                    files.push(pb);
                }
            }
        }
        if files.is_empty() {
            let fallback = std::path::PathBuf::from(r"C:\ProgramData\D-PDU API\pdu_api_root.xml");
            println!("kayıtlı root bulunamadı, varsayılan: {}", fallback.display());
            files.push(fallback);
        }
    }

    for path in files {
        if !path.exists() {
            if dry || sub != "install" {
                println!("{} yok → atlandı", path.display());
                continue;
            }
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).ok();
            }
            std::fs::write(&path, default_root_xml())?;
            println!("root oluşturuldu: {}", path.display());
            #[cfg(windows)]
            if root_xml.is_none() {
                for view in drv::registry::View::all() {
                    if drv::registry::root_file(view).is_none() {
                        drv::registry::set_root_file(view, &path.to_string_lossy())?;
                        println!("registry {}: Root File yazıldı", view.label());
                    }
                }
            }
        }

        match sub.as_str() {
            "install" => {
                let mut spec = drv::InstallSpec::new(&dll_path);
                if let Some(t) = &targets {
                    spec.targets = t.clone();
                }
                let (new_xml, report) = drv::install_in_file(&path, &spec, dry)?;
                println!("{} → {}", path.display(), report);
                if dry {
                    println!("--- önizleme (ilk 1200 karakter) ---");
                    println!("{}", &new_xml[..new_xml.len().min(1200)]);
                }
            }
            "restore" => {
                let (_new_xml, n) = drv::restore_in_file(&path, dry)?;
                println!(
                    "{} → {}",
                    path.display(),
                    if n > 0 {
                        format!("{n} alias geri yazıldı")
                    } else {
                        "değişiklik yok (zaten temiz)".to_string()
                    }
                );
            }
            _ => {
                let loaded = drv::load(&path)?;
                println!("\n{} (kodlama: {:?})", path.display(), loaded.encoding);
                for (name, lib) in drv::summarize(&loaded.text) {
                    let ours = lib.to_lowercase().contains("pduapi_remote");
                    println!(
                        "  {:<24} {}{}",
                        name,
                        if ours { "» " } else { "  " },
                        drv::uri_to_path(&lib)
                    );
                }
                let pending = loaded.text.matches(drv::BACKUP_BEGIN).count();
                if pending > 0 {
                    println!("  (yedekte bekleyen orijinal blok: {pending})");
                }
            }
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().cloned().unwrap_or_else(|| "help".into());
    let rest = if args.len() > 1 { &args[1..] } else { &[][..] };

    match cmd.as_str() {
        "operator" => {
            let o = parse_opts(rest);
            if o.gui {
                #[cfg(feature = "gui")]
                {
                    return gui::run_operator(o);
                }
                #[cfg(not(feature = "gui"))]
                {
                    anyhow::bail!("--gui için `cargo build --features gui` ile derleyin");
                }
            }
            let n = operator_session(o, None, print_sink()).await?;
            println!("toplam {n} pong");
            Ok(())
        }
        "agent" => {
            let o = parse_opts(rest);
            if o.gui {
                #[cfg(feature = "gui")]
                {
                    return gui::run_agent(o);
                }
                #[cfg(not(feature = "gui"))]
                {
                    anyhow::bail!("--gui için `cargo build --features gui` ile derleyin");
                }
            }
            let n = agent_session(o, print_sink()).await?;
            println!("ajan oturumu kapandı ({n} istek)");
            Ok(())
        }
        "selftest" => {
            let o = parse_opts(rest);
            selftest(o.pings).await
        }
        "drivers" => drivers_cmd(rest),
        "obj-probe" => obj_probe(rest),
        "vendor-probe" => vendor_probe(rest),
        "net-adapter" => net_adapter_cmd(rest),
        "fake-doip" => {
            let mut listen = "127.0.0.1:13451".to_string();
            let mut vin = "WVWZZZ1JZX000001".to_string();
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--listen" => {
                        if let Some(v) = it.next() {
                            listen = v.clone();
                        }
                    }
                    "--vin" => {
                        if let Some(v) = it.next() {
                            vin = v.clone();
                        }
                    }
                    _ => {}
                }
            }
            fake_doip(&listen, &vin).await
        }
        "doip-client" => {
            let mut addr = "127.0.0.1:13450".to_string();
            let mut uds = "22F190".to_string();
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--addr" => {
                        if let Some(v) = it.next() {
                            addr = v.clone();
                        }
                    }
                    "--uds" => {
                        if let Some(v) = it.next() {
                            uds = v.clone();
                        }
                    }
                    _ => {}
                }
            }
            doip_client(&addr, &uds).await
        }
        "devices" => {
            let mut root: Option<std::path::PathBuf> = None;
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                if a == "--root-xml" {
                    root = it.next().map(std::path::PathBuf::from);
                }
            }
            let list = ut_agent::discover(root.as_deref());
            println!("{}", ut_agent::describe(&list));
            match ut_agent::pick_loadable(&list) {
                Some(p) => println!("yüklenebilir (bu süreçte): {}", p.short_name),
                None => println!("bu süreçte yüklenebilir provider yok (bitlik/kurulum)"),
            }
            Ok(())
        }
        "dpdu-client" => {
            let o = parse_opts(rest);
            let addr = o
                .dpdu_connect
                .unwrap_or_else(|| ut_dpdu_api::local::DEFAULT_LOCAL_ADDR.to_string());
            let mut c = ut_dpdu_api::local::LocalClient::connect(&addr)
                .with_context(|| format!("yerel D-PDU soketine bağlanılamadı: {addr}"))?;
            let id = c.next_id();
            let env = ut_dpdu_api::RpcEnvelope {
                session_id: c.session_id(),
                request_id: id,
                payload: ut_dpdu_api::RpcCall::GetVersion,
            };
            let reply = c.call(&env)?;
            println!("{}", serde_json::to_string_pretty(&reply.payload)?);
            Ok(())
        }
        _ => {
            println!("kullanım:");
            println!("  uzak-tuner operator --relay ws://HOST:PORT/ws [--pings N] [--name AD]");
            println!("  uzak-tuner agent    --relay ws://HOST:PORT/ws --code KOD [--name AD]");
            println!("  uzak-tuner selftest [--pings N]");
            println!("  uzak-tuner dpdu-client [--dpdu-connect 127.0.0.1:27900]");
            println!("  uzak-tuner drivers [status|install|restore] [--root-xml YOL] [--dll YOL] [--dry-run]");
            println!("  uzak-tuner devices [--root-xml YOL]   # kayıtlı D-PDU provider'ları");
            println!("  uzak-tuner vendor-probe --dll X.dll [--helper ut-dpdu-helper.exe]");
            println!("  uzak-tuner agent ... [--vendor PDUAPI_*.dll] [--helper ut-dpdu-helper.exe]");
            println!("  operator/agent: --dpdu-listen ADDR ile yerel D-PDU/J2534 köprüsü açar");
            println!("  uzak-tuner agent ... --passthru PassThru.dll   # J2534 vendor DLL");
            Ok(())
        }
    }
}
