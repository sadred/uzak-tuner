//! Ajan tarafı DoIP köprüsü: operatörden gelen çerçeveyi araçtaki gerçek DoIP
//! geçidine (ENET / VAS6154A Wi-Fi) iletir ve yanıtı geri getirir.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use ut_doip::{Frame, HEADER_LEN, MAX_PAYLOAD};

pub struct DoipLink {
    addr: String,
    stream: Option<TcpStream>,
}

impl DoipLink {
    pub fn new(addr: impl Into<String>) -> Self {
        Self { addr: addr.into(), stream: None }
    }

    fn ensure(&mut self) -> anyhow::Result<&mut TcpStream> {
        if self.stream.is_none() {
            let s = TcpStream::connect(&self.addr)
                .map_err(|e| anyhow::anyhow!("DoIP geçidine bağlanamadı ({}): {e}", self.addr))?;
            s.set_nodelay(true).ok();
            s.set_read_timeout(Some(Duration::from_secs(30))).ok();
            s.set_write_timeout(Some(Duration::from_secs(10))).ok();
            self.stream = Some(s);
        }
        Ok(self.stream.as_mut().expect("stream"))
    }

    /// Bir DoIP çerçevesi gönderir, tek çerçeve yanıt okur.
    pub fn exchange(&mut self, request: &[u8]) -> anyhow::Result<Vec<u8>> {
        {
            let s = self.ensure()?;
            s.write_all(request)?;
            s.flush()?;
        }
        // yanıtı oku (başlık + yük)
        let mut header = [0u8; HEADER_LEN];
        {
            let s = self.stream.as_mut().expect("stream");
            s.read_exact(&mut header)
                .map_err(|e| anyhow::anyhow!("DoIP yanıt başlığı okunamadı: {e}"))?;
        }
        let len = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if len > MAX_PAYLOAD {
            anyhow::bail!("DoIP yanıt yükü çok büyük: {len}");
        }
        let mut body = vec![0u8; len];
        if len > 0 {
            let s = self.stream.as_mut().expect("stream");
            s.read_exact(&mut body)
                .map_err(|e| anyhow::anyhow!("DoIP yanıt gövdesi okunamadı: {e}"))?;
        }
        let mut out = header.to_vec();
        out.extend_from_slice(&body);
        // çözülebildiğini doğrula (bozuk çerçeveyi operatöre geçirmeyelim)
        Frame::decode(&out).map_err(|e| anyhow::anyhow!("DoIP yanıtı çözülemedi: {e}"))?;
        Ok(out)
    }

    pub fn reset(&mut self) {
        self.stream = None;
    }
}
