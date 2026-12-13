//! WebSocket'i bayt akışı gibi gösteren köprü (TLS/IP katmanı bunun üzerine biner).

use futures_util::{SinkExt, StreamExt};
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Incoming = Result<Vec<u8>, io::Error>;

pub struct WsIo {
    out: mpsc::UnboundedSender<Message>,
    inc: mpsc::UnboundedReceiver<Incoming>,
    rbuf: Vec<u8>,
    closed: bool,
}

impl WsIo {
    /// Hazır bir WebSocket'i arka planda süren bayt kanalına çevirir.
    pub fn spawn(ws: WebSocketStream<MaybeTlsStream<TcpStream>>) -> Self {
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Message>();
        let (in_tx, in_rx) = mpsc::unbounded_channel::<Incoming>();

        tokio::spawn(async move {
            let (mut sink, mut stream) = ws.split();
            loop {
                tokio::select! {
                    m = out_rx.recv() => match m {
                        Some(m) => { if sink.send(m).await.is_err() { break; } }
                        None => break,
                    },
                    item = stream.next() => match item {
                        Some(Ok(Message::Binary(b))) => { if in_tx.send(Ok(b)).is_err() { break; } }
                        Some(Ok(Message::Text(t))) => { if in_tx.send(Ok(t.into_bytes())).is_err() { break; } }
                        Some(Ok(Message::Ping(p))) => { let _ = sink.send(Message::Pong(p)).await; }
                        Some(Ok(Message::Close(_))) | None => {
                            let _ = in_tx.send(Err(io::Error::new(
                                io::ErrorKind::UnexpectedEof,
                                "relay bağlantısı kapandı",
                            )));
                            break;
                        }
                        Some(Err(e)) => {
                            let _ = in_tx.send(Err(io::Error::new(io::ErrorKind::Other, e.to_string())));
                            break;
                        }
                        _ => {}
                    }
                }
            }
        });

        Self { out: out_tx, inc: in_rx, rbuf: Vec::new(), closed: false }
    }
}

impl AsyncRead for WsIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        loop {
            if !self.rbuf.is_empty() {
                let n = buf.remaining().min(self.rbuf.len());
                let chunk: Vec<u8> = self.rbuf.drain(..n).collect();
                buf.put_slice(&chunk);
                return Poll::Ready(Ok(()));
            }
            match self.inc.poll_recv(cx) {
                Poll::Ready(Some(Ok(b))) => {
                    if b.is_empty() {
                        continue;
                    }
                    self.rbuf = b;
                }
                Poll::Ready(Some(Err(e))) => return Poll::Ready(Err(e)),
                Poll::Ready(None) => return Poll::Ready(Ok(())), // EOF
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl AsyncWrite for WsIo {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        self.out
            .send(Message::Binary(buf.to_vec()))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "relay'e yazılamadı"))?;
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        if !self.closed {
            self.closed = true;
            let _ = self.out.send(Message::Close(None));
        }
        Poll::Ready(Ok(()))
    }
}
