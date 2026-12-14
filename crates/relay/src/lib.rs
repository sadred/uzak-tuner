//! Uzak Tuner — relay sunucusu.
//!
//! Görev: iki istemciyi (Operator/Agent) 10 karakterlik yol üzerinden eşleştirmek ve
//! kayıttan sonra binary çerçeveleri **bayt bayt** iletmek. İçerik göremez (uçtan uca TLS).

use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::Message;
use ut_protocol::{Role, Route, RelayClientMsg, RelayServerMsg, RELAY_PROTOCOL_VERSION};

pub const DEFAULT_LOBBY_TTL: Duration = Duration::from_secs(15 * 60);

#[derive(Default)]
pub struct RelayState {
    lobbies: Mutex<HashMap<String, Lobby>>,
}

struct Lobby {
    resume_verifier: String,
    operator: Option<mpsc::UnboundedSender<Message>>,
    agent: Option<mpsc::UnboundedSender<Message>>,
    #[allow(dead_code)]
    created: Instant,
    last_activity: Instant,
}

impl RelayState {
    async fn lobby_count(&self) -> usize {
        self.lobbies.lock().await.len()
    }
}

fn json_msg(m: &RelayServerMsg) -> Message {
    Message::Text(serde_json::to_string(m).unwrap_or_else(|_| "{\"type\":\"error\",\"message\":\"encode\"}".into()))
}

/// Relay'i verilen adreste çalıştırır (sonsuz döngü).
/// Süreç başlangıcı (/status uptime için).
static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

pub async fn run(addr: SocketAddr, ttl: Duration) -> Result<()> {
    serve(addr, ttl, None).await
}

/// TLS (wss) destekli servis. `acceptor` `None` ise düz `ws://`.
pub async fn serve(
    addr: SocketAddr,
    ttl: Duration,
    acceptor: Option<tokio_rustls::TlsAcceptor>,
) -> Result<()> {
    let listener = TcpListener::bind(addr).await?;
    let _ = START.set(std::time::Instant::now());
    let state = Arc::new(RelayState::default());
    println!(
        "relay dinliyor: {}://{addr}/ws  (lobi TTL {} s)",
        if acceptor.is_some() { "wss" } else { "ws" },
        ttl.as_secs()
    );

    let house = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            let mut map = house.lobbies.lock().await;
            let before = map.len();
            map.retain(|_, l| {
                l.operator.is_some()
                    || l.agent.is_some()
                    || l.last_activity.elapsed() < ttl
            });
            let removed = before - map.len();
            if removed > 0 {
                println!("housekeeping: {removed} bayat lobi silindi, kalan {}", map.len());
            }
        }
    });

    loop {
        let (sock, peer) = listener.accept().await?;
        let st = state.clone();
        let acc = acceptor.clone();
        tokio::spawn(async move {
            match acc {
                Some(a) => match a.accept(sock).await {
                    Ok(tls) => {
                        if let Err(e) = handle_conn(tls, st).await {
                            eprintln!("bağlantı {peer} (TLS) kapandı: {e}");
                        }
                    }
                    Err(e) => eprintln!("TLS el sıkışması {peer}: {e}"),
                },
                None => {
                    if let Err(e) = handle_conn(sock, st).await {
                        eprintln!("bağlantı {peer} kapandı: {e}");
                    }
                }
            }
        });
    }
}


/// Sokete dokunmadan istek satırını okur (`peek`). WS el sıkışması tüketilmez.
///
/// Yalnız HTTP sağlık isteklerini ayırt etmek için kullanılır: WS yükseltmesi de `GET` ile
/// başladığından yol kontrol edilmelidir (`/health`), aksi hâlde gerçek bağlantılar 404 alır.
async fn peek_request_line(sock: &TcpStream) -> Option<String> {
    let mut buf = vec![0u8; 1024];
    let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
    loop {
        match sock.peek(&mut buf).await {
            Ok(0) => return None,
            Ok(n) => {
                if let Some(pos) = buf[..n].windows(2).position(|w| w == b"\r\n") {
                    return Some(String::from_utf8_lossy(&buf[..pos]).to_string());
                }
                if n >= buf.len() || tokio::time::Instant::now() >= deadline {
                    return Some(String::from_utf8_lossy(&buf[..n]).to_string());
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(_) => return None,
        }
    }
}

/// `GET /health ...` mi? (`/ws` yükseltmesi sağlık sayılmaz.)
async fn is_health_request(sock: &TcpStream) -> bool {
    let Some(line) = peek_request_line(sock).await else {
        return false;
    };
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    method == "GET" && path.starts_with("/health")
}

/// Başı okunmuş akış: tampondaki baytlar önce, sonra alt akış.
struct PrefixedStream<S> {
    prefix: Vec<u8>,
    pos: usize,
    inner: S,
}

impl<S: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for PrefixedStream<S> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if self.pos < self.prefix.len() {
            let n = (self.prefix.len() - self.pos).min(buf.remaining());
            let start = self.pos;
            buf.put_slice(&self.prefix[start..start + n]);
            self.pos += n;
            return std::task::Poll::Ready(Ok(()));
        }
        std::pin::Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for PrefixedStream<S> {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.inner).poll_write(cx, buf)
    }
    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// İstek başlığını okur (en çok 8 KiB, 5 s). Dönen baytlar `PrefixedStream` ile geri verilir.
async fn read_http_head<S>(sock: &mut S) -> std::io::Result<Vec<u8>>
where
    S: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::AsyncReadExt;
    let mut head: Vec<u8> = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if head.len() >= 8192 || tokio::time::Instant::now() >= deadline {
            return Ok(head);
        }
        match tokio::time::timeout(Duration::from_millis(200), sock.read(&mut byte)).await {
            Ok(Ok(0)) => return Ok(head),
            Ok(Ok(_)) => {
                head.push(byte[0]);
                if head.ends_with(b"\r\n\r\n") {
                    return Ok(head);
                }
            }
            Ok(Err(e)) => return Err(e),
            Err(_) => {
                if !head.is_empty() {
                    return Ok(head);
                }
            }
        }
    }
}

fn header_value<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        if k.trim().eq_ignore_ascii_case(name) {
            Some(v.trim())
        } else {
            None
        }
    })
}

/// Tek WebSocket bağlantısını işler (düz TCP veya TLS akışı).
pub async fn handle_conn<S>(mut sock: S, state: Arc<RelayState>) -> Result<()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    // --- HTTP başlığını oku ve karar ver -------------------------------------
    let head = read_http_head(&mut sock).await?;
    let head_txt = String::from_utf8_lossy(&head).to_string();
    let first_line = head_txt.lines().next().unwrap_or("").to_string();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    let wants_upgrade = header_value(&head_txt, "upgrade")
        .map(|v| v.eq_ignore_ascii_case("websocket"))
        .unwrap_or(false);

    if method == "GET" && path.starts_with("/status") {
        // İzleme için JSON özet: sürüm, çalışma süresi, lobi/peer sayısı.
        let body = {
            let map = state.lobbies.lock().await;
            let lobbies = map.len();
            let paired = map.values().filter(|l| l.operator.is_some() && l.agent.is_some()).count();
            format!(
                "{{\"version\":\"{}\",\"uptime_s\":{},\"lobbies\":{},\"paired\":{}}}",
                std::env::var("UT_RELAY_VERSION")
                    .unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_string()),
                START.get().map(|t| t.elapsed().as_secs()).unwrap_or(0),
                lobbies,
                paired
            )
        };
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        use tokio::io::AsyncWriteExt;
        sock.write_all(resp.as_bytes()).await?;
        let _ = sock.shutdown().await;
        return Ok(());
    }

    if method == "GET" && path.starts_with("/health") {
        let body = "ok";
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        use tokio::io::AsyncWriteExt;
        sock.write_all(resp.as_bytes()).await?;
        let _ = sock.shutdown().await;
        return Ok(());
    }

    if !wants_upgrade {
        // Yükseltme yok: ters vekil/istemci ne olduğunu anlasın (502 yerine anlamlı kod).
        let (code, msg) = if path.starts_with("/ws") {
            (
                "426 Upgrade Required",
                "bu uç nokta WebSocket yükseltmesi bekler (Upgrade: websocket)",
            )
        } else {
            ("404 Not Found", "yalnız /ws ve /health")
        };
        let resp = format!(
            "HTTP/1.1 {code}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            msg.len(),
            msg
        );
        use tokio::io::AsyncWriteExt;
        println!("HTTP reddi: {first_line} → {code}");
        sock.write_all(resp.as_bytes()).await?;
        let _ = sock.shutdown().await;
        return Ok(());
    }

    // Yükseltme var: okunan başlığı geri vererek tungstenite'e devret.
    let prefixed = PrefixedStream { prefix: head, pos: 0, inner: sock };
    let ws = match tokio_tungstenite::accept_async(prefixed).await {
        Ok(w) => w,
        Err(e) => {
            eprintln!("WS el sıkışması başarısız ({first_line}): {e}");
            return Ok(());
        }
    };

    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
    let mut reg: Option<(String, Role)> = None;

    loop {
        tokio::select! {
            out = rx.recv() => {
                match out {
                    Some(m) => { if sink.send(m).await.is_err() { break; } }
                    None => break,
                }
            }
            incoming = stream.next() => {
                let Some(item) = incoming else { break };
                let msg = match item { Ok(m) => m, Err(_) => break };
                match msg {
                    Message::Text(text) => {
                        match serde_json::from_str::<RelayClientMsg>(&text) {
                            Ok(m) => {
                                if let Err(msg) = handle_json(m, &state, &tx, &mut reg, &mut sink).await {
                                    let _ = sink.send(json_msg(&RelayServerMsg::Error { message: msg })).await;
                                }
                            }
                            Err(e) => {
                                let _ = sink
                                    .send(json_msg(&RelayServerMsg::Error {
                                        message: format!("geçersiz mesaj: {e}"),
                                    }))
                                    .await;
                            }
                        }
                    }
                    Message::Binary(b) => {
                        if let Some((route, role)) = reg.clone() {
                            state.forward(&route, role, b).await;
                        }
                    }
                    Message::Ping(p) => { let _ = sink.send(Message::Pong(p)).await; }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
        }
    }

    // Kopuş: karşı tarafa haber ver, slotu boşalt (lobi resume için yaşamaya devam eder).
    if let Some((route, role)) = reg {
        let mut map = state.lobbies.lock().await;
        if let Some(l) = map.get_mut(&route) {
            match role {
                Role::Operator => l.operator = None,
                Role::Agent => l.agent = None,
            }
            l.last_activity = Instant::now();
            let peer_tx = match role {
                Role::Operator => l.agent.clone(),
                Role::Agent => l.operator.clone(),
            };
            if let Some(p) = peer_tx {
                let _ = p.send(json_msg(&RelayServerMsg::PeerLeft {
                    reason: format!("{} ayrıldı", role.as_str()),
                }));
            }
        }
    }
    Ok(())
}

async fn handle_json<S>(
    msg: RelayClientMsg,
    state: &Arc<RelayState>,
    tx: &mpsc::UnboundedSender<Message>,
    reg: &mut Option<(String, Role)>,
    sink: &mut futures_util::stream::SplitSink<tokio_tungstenite::WebSocketStream<S>, Message>,
) -> std::result::Result<(), String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    match msg {
        RelayClientMsg::CreateLobby { protocol_version, resume_verifier } => {
            if protocol_version != RELAY_PROTOCOL_VERSION {
                return Err(format!("protokol sürümü desteklenmiyor: {protocol_version}"));
            }
            if resume_verifier.len() != 64 || !resume_verifier.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err("resume_verifier 64 hex karakter olmalı".into());
            }
            let mut map = state.lobbies.lock().await;
            let mut route = Route::generate();
            while map.contains_key(route.as_str()) {
                route = Route::generate();
            }
            let now = Instant::now();
            map.insert(
                route.as_str().to_string(),
                Lobby {
                    resume_verifier,
                    operator: Some(tx.clone()),
                    agent: None,
                    created: now,
                    last_activity: now,
                },
            );
            *reg = Some((route.as_str().to_string(), Role::Operator));
            let _ = sink
                .send(json_msg(&RelayServerMsg::LobbyCreated { route: route.as_str().into() }))
                .await;
            println!("lobi açıldı: {route} (toplam {})", map.len());
            Ok(())
        }
        RelayClientMsg::ResumeLobby { protocol_version, route, resume_token } => {
            if protocol_version != RELAY_PROTOCOL_VERSION {
                return Err(format!("protokol sürümü desteklenmiyor: {protocol_version}"));
            }
            // İstemci `resume_token` alanında **verifier**'ı (SHA-256 hex) gönderir — CreateLobby
            // ile aynı biçim. Eskiden burada token metni yeniden hash'leniyordu; bu yüzden
            // doğrulama asla tutmuyordu (resume sessizce reddediliyordu).
            let verifier = resume_token.clone();
            let mut map = state.lobbies.lock().await;
            let l = map.get_mut(&route).ok_or("lobi bulunamadı")?;
            if l.resume_verifier != verifier {
                return Err("resume token reddedildi".into());
            }
            l.operator = Some(tx.clone());
            l.last_activity = Instant::now();
            let agent_tx = l.agent.clone();
            *reg = Some((route.clone(), Role::Operator));
            let _ = sink
                .send(json_msg(&RelayServerMsg::LobbyResumed { route: route.clone() }))
                .await;
            if let Some(a) = agent_tx {
                let _ = a.send(json_msg(&RelayServerMsg::PeerJoined { role: Role::Operator }));
                let _ = sink.send(json_msg(&RelayServerMsg::PeerJoined { role: Role::Agent })).await;
            }
            println!("lobi devam ettirildi: {route}");
            Ok(())
        }
        RelayClientMsg::JoinLobby { protocol_version, route } => {
            if protocol_version != RELAY_PROTOCOL_VERSION {
                return Err(format!("protokol sürümü desteklenmiyor: {protocol_version}"));
            }
            let mut map = state.lobbies.lock().await;
            let l = map.get_mut(&route).ok_or("lobi bulunamadı")?;
            if let Some(old) = l.agent.take() {
                let _ = old.send(json_msg(&RelayServerMsg::PeerLeft {
                    reason: "yeni agent bağlandı".into(),
                }));
            }
            l.agent = Some(tx.clone());
            l.last_activity = Instant::now();
            let operator_tx = l.operator.clone();
            *reg = Some((route.clone(), Role::Agent));
            let _ = sink.send(json_msg(&RelayServerMsg::LobbyJoined { role: Role::Agent })).await;
            if let Some(o) = operator_tx {
                let _ = o.send(json_msg(&RelayServerMsg::PeerJoined { role: Role::Agent }));
                let _ = sink.send(json_msg(&RelayServerMsg::PeerJoined { role: Role::Operator })).await;
                println!("eşleşti: {route}");
            } else {
                println!("agent bekliyor: {route}");
            }
            Ok(())
        }
    }
}

impl RelayState {
    async fn forward(&self, route: &str, from: Role, data: Vec<u8>) {
        let mut map = self.lobbies.lock().await;
        if let Some(l) = map.get_mut(route) {
            l.last_activity = Instant::now();
            let target = match from {
                Role::Operator => l.agent.clone(),
                Role::Agent => l.operator.clone(),
            };
            if let Some(t) = target {
                let _ = t.send(Message::Binary(data));
            }
        }
    }
}

impl RelayState {
    pub async fn len(&self) -> usize {
        self.lobby_count().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HTTP katmanı: /health → 200, yükseltmesiz /ws → 426, başka yol → 404.
    /// (Eskiden bunlar sessizce kapatılıyordu; ters vekil 502 görüyordu.)
    #[tokio::test]
    async fn http_layer_answers_with_real_status_codes() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn request(raw: &'static str) -> String {
            let (mut client, server) = tokio::io::duplex(8192);
            let state = Arc::new(RelayState::default());
            tokio::spawn(async move {
                let _ = handle_conn(server, state).await;
            });
            client.write_all(raw.as_bytes()).await.unwrap();
            let mut buf = vec![0u8; 256];
            let n = client.read(&mut buf).await.unwrap_or(0);
            String::from_utf8_lossy(&buf[..n]).to_string()
        }

        let health = request("GET /health HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(health.starts_with("HTTP/1.1 200"), "health: {health}");

        let ws_plain = request("GET /ws HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(ws_plain.starts_with("HTTP/1.1 426"), "yükseltmesiz /ws: {ws_plain}");

        let other = request("GET /robots.txt HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(other.starts_with("HTTP/1.1 404"), "başka yol: {other}");

        let status = request("GET /status HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(status.starts_with("HTTP/1.1 200"), "status: {status}");
        assert!(status.contains("\"lobbies\""), "status gövdesi JSON değil: {status}");
    }

    #[tokio::test]
    async fn create_join_and_binary_forward() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);

        let handle = tokio::spawn(async move { run(addr, Duration::from_secs(60)).await });
        tokio::time::sleep(Duration::from_millis(300)).await;

        let url = format!("ws://{addr}/ws");
        let (op, _) = tokio_tungstenite::connect_async(&url).await.expect("operator bağlantısı");
        let (mut op_sink, mut op_stream) = op.split();
        op_sink
            .send(Message::Text(
                serde_json::to_string(&RelayClientMsg::CreateLobby {
                    protocol_version: RELAY_PROTOCOL_VERSION,
                    resume_verifier: "a".repeat(64),
                })
                .unwrap(),
            ))
            .await
            .unwrap();
        let route = match op_stream.next().await.unwrap().unwrap() {
            Message::Text(t) => {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                assert_eq!(v["type"], "lobby_created");
                v["route"].as_str().unwrap().to_string()
            }
            other => panic!("beklenmeyen: {other:?}"),
        };
        assert_eq!(route.len(), 10);

        let (ag, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
        let (mut ag_sink, mut ag_stream) = ag.split();
        ag_sink
            .send(Message::Text(
                serde_json::to_string(&RelayClientMsg::JoinLobby {
                    protocol_version: RELAY_PROTOCOL_VERSION,
                    route: route.clone(),
                })
                .unwrap(),
            ))
            .await
            .unwrap();

        // agent: lobby_joined + peer_joined
        let mut seen_join = false;
        let mut seen_peer = false;
        while !(seen_join && seen_peer) {
            match ag_stream.next().await.unwrap().unwrap() {
                Message::Text(t) => {
                    if t.contains("lobby_joined") { seen_join = true; }
                    if t.contains("peer_joined") { seen_peer = true; }
                }
                _ => {}
            }
        }
        // operator: peer_joined
        match op_stream.next().await.unwrap().unwrap() {
            Message::Text(t) => assert!(t.contains("peer_joined")),
            other => panic!("beklenmeyen: {other:?}"),
        }

        // binary forward testi: operator -> agent
        op_sink.send(Message::Binary(vec![9, 8, 7])).await.unwrap();
        let got = tokio::time::timeout(Duration::from_secs(5), ag_stream.next())
            .await
            .expect("timeout")
            .unwrap()
            .unwrap();
        assert_eq!(got, Message::Binary(vec![9, 8, 7]));

        handle.abort();
    }

    #[tokio::test]
    async fn unknown_lobby_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let handle = tokio::spawn(async move { run(addr, Duration::from_secs(60)).await });
        tokio::time::sleep(Duration::from_millis(300)).await;

        let (ag, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws")).await.unwrap();
        let (mut sink, mut stream) = ag.split();
        sink.send(Message::Text(
            serde_json::to_string(&RelayClientMsg::JoinLobby {
                protocol_version: RELAY_PROTOCOL_VERSION,
                route: "ABCDEFGHJK".into(),
            })
            .unwrap(),
        ))
        .await
        .unwrap();
        match stream.next().await.unwrap().unwrap() {
            Message::Text(t) => assert!(t.contains("\"error\"")),
            other => panic!("beklenmeyen: {other:?}"),
        }
        handle.abort();
    }
}
