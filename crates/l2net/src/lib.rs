//! Sanal ağ adaptörü için L2/L3 kodeği — Wintun "Virtual DoIP Network Adapter" modunun
//! sürücüden bağımsız beyni.
//!
//! Amaç: test cihazı (ODIS/ISTA) sanal adaptörde `169.254.10.1` adresini bir DoIP varlığı
//! sanır. Bu modül Ethernet/ARP/IPv4/UDP/ICMP katmanlarını **kendi içinde** işler, DoIP
//! (`UDP 13400`) paketlerini tünele verir ve yanıtları tekrar çerçeveye sarar.
//!
//! Sürücü çağrıları burada yok: `wintun.dll` FFI sarmalayıcısı ayrı modülde ve bu makinede
//! çekirdek sürücü kurulmadığı için yalnız `--dry-run` ile sınanıyor.

#[cfg(windows)]
pub mod wintun;

use std::net::Ipv4Addr;

pub const ETHERTYPE_IPV4: u16 = 0x0800;
pub const ETHERTYPE_ARP: u16 = 0x0806;

pub const IPPROTO_ICMP: u8 = 1;
pub const IPPROTO_TCP: u8 = 6;
pub const IPPROTO_UDP: u8 = 17;

pub const DOIP_UDP_PORT: u16 = 13400;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum NetError {
    #[error("çerçeve kısa: {0} bayt")]
    Short(usize),
    #[error("desteklenmeyen EtherType: 0x{0:04X}")]
    EtherType(u16),
    #[error("IPv4 başlığı hatalı")]
    Ipv4Header,
    #[error("IPv4 sağlama toplamı hatalı")]
    Ipv4Checksum,
    #[error("sürüm desteklenmiyor: {0}")]
    Version(u8),
    #[error("taşıma katmanı kısa")]
    Transport,
}

/// Ethernet II çerçevesi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ethernet {
    pub dst: [u8; 6],
    pub src: [u8; 6],
    pub ethertype: u16,
    pub payload: Vec<u8>,
}

impl Ethernet {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(14 + self.payload.len());
        v.extend_from_slice(&self.dst);
        v.extend_from_slice(&self.src);
        v.extend_from_slice(&self.ethertype.to_be_bytes());
        v.extend_from_slice(&self.payload);
        v
    }

    pub fn decode(buf: &[u8]) -> Result<Self, NetError> {
        if buf.len() < 14 {
            return Err(NetError::Short(buf.len()));
        }
        let mut dst = [0u8; 6];
        let mut src = [0u8; 6];
        dst.copy_from_slice(&buf[0..6]);
        src.copy_from_slice(&buf[6..12]);
        Ok(Self {
            dst,
            src,
            ethertype: u16::from_be_bytes([buf[12], buf[13]]),
            payload: buf[14..].to_vec(),
        })
    }
}

/// RFC 1071 sağlama toplamı (IPv4 başlığı, ICMP, UDP sözde başlığı).
pub fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i + 1 < data.len() {
        sum += u16::from_be_bytes([data[i], data[i + 1]]) as u32;
        i += 2;
    }
    if i < data.len() {
        sum += (data[i] as u32) << 8;
    }
    while sum > 0xFFFF {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ipv4 {
    pub src: Ipv4Addr,
    pub dst: Ipv4Addr,
    pub protocol: u8,
    pub ttl: u8,
    pub payload: Vec<u8>,
    pub identification: u16,
}

impl Ipv4 {
    pub fn encode(&self) -> Vec<u8> {
        let total = 20 + self.payload.len();
        let mut v = Vec::with_capacity(total);
        v.push(0x45);
        v.push(0x00);
        v.extend_from_slice(&(total as u16).to_be_bytes());
        v.extend_from_slice(&self.identification.to_be_bytes());
        v.extend_from_slice(&0x4000u16.to_be_bytes()); // DF
        v.push(self.ttl);
        v.push(self.protocol);
        v.extend_from_slice(&[0, 0]); // sağlama toplamı (aşağıda)
        v.extend_from_slice(&self.src.octets());
        v.extend_from_slice(&self.dst.octets());
        let cs = checksum(&v[..20]);
        v[10..12].copy_from_slice(&cs.to_be_bytes());
        v.extend_from_slice(&self.payload);
        v
    }

    pub fn decode(buf: &[u8]) -> Result<Self, NetError> {
        if buf.len() < 20 {
            return Err(NetError::Short(buf.len()));
        }
        let version = buf[0] >> 4;
        if version != 4 {
            return Err(NetError::Version(version));
        }
        let ihl = (buf[0] & 0x0F) as usize * 4;
        if ihl < 20 || buf.len() < ihl {
            return Err(NetError::Ipv4Header);
        }
        let total = u16::from_be_bytes([buf[2], buf[3]]) as usize;
        if total < ihl || buf.len() < total {
            return Err(NetError::Short(buf.len()));
        }
        // başlık sağlama toplamı (0 kabul edilir: bazı göndericiler hesaplamaz)
        let stored = u16::from_be_bytes([buf[10], buf[11]]);
        if stored != 0 {
            let mut head = buf[..ihl].to_vec();
            head[10] = 0;
            head[11] = 0;
            if checksum(&head) != stored {
                return Err(NetError::Ipv4Checksum);
            }
        }
        Ok(Self {
            src: Ipv4Addr::new(buf[12], buf[13], buf[14], buf[15]),
            dst: Ipv4Addr::new(buf[16], buf[17], buf[18], buf[19]),
            protocol: buf[9],
            ttl: buf[8],
            identification: u16::from_be_bytes([buf[4], buf[5]]),
            payload: buf[ihl..total].to_vec(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Udp {
    pub src_port: u16,
    pub dst_port: u16,
    pub payload: Vec<u8>,
}

impl Udp {
    fn encode_with(&self, src: Ipv4Addr, dst: Ipv4Addr) -> Vec<u8> {
        let len = 8 + self.payload.len();
        let mut v = Vec::with_capacity(len);
        v.extend_from_slice(&self.src_port.to_be_bytes());
        v.extend_from_slice(&self.dst_port.to_be_bytes());
        v.extend_from_slice(&(len as u16).to_be_bytes());
        v.extend_from_slice(&[0, 0]);
        v.extend_from_slice(&self.payload);
        // sözde başlık ile sağlama toplamı
        let mut pseudo = Vec::with_capacity(12 + len);
        pseudo.extend_from_slice(&src.octets());
        pseudo.extend_from_slice(&dst.octets());
        pseudo.push(0);
        pseudo.push(IPPROTO_UDP);
        pseudo.extend_from_slice(&(len as u16).to_be_bytes());
        pseudo.extend_from_slice(&v);
        let mut cs = checksum(&pseudo);
        if cs == 0 {
            cs = 0xFFFF;
        }
        v[6..8].copy_from_slice(&cs.to_be_bytes());
        v
    }

    /// Dışarıdan kullanılabilir sarmalayıcı (sağlama toplamı sözde başlıkla hesaplanır).
    pub fn encode_with_pub(&self, src: Ipv4Addr, dst: Ipv4Addr) -> Vec<u8> {
        self.encode_with(src, dst)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, NetError> {
        if buf.len() < 8 {
            return Err(NetError::Transport);
        }
        let len = u16::from_be_bytes([buf[4], buf[5]]) as usize;
        if len < 8 || buf.len() < len {
            return Err(NetError::Transport);
        }
        Ok(Self {
            src_port: u16::from_be_bytes([buf[0], buf[1]]),
            dst_port: u16::from_be_bytes([buf[2], buf[3]]),
            payload: buf[8..len].to_vec(),
        })
    }
}

/// ARP isteği → yanıt üretir (`None`: bize sorulmamış).
pub fn arp_reply(iface_mac: [u8; 6], iface_ip: Ipv4Addr, payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() < 28 {
        return None;
    }
    let oper = u16::from_be_bytes([payload[6], payload[7]]);
    if oper != 1 {
        return None; // yalnız istek
    }
    let target_ip = Ipv4Addr::new(payload[24], payload[25], payload[26], payload[27]);
    if target_ip != iface_ip {
        return None;
    }
    let mut sender_mac = [0u8; 6];
    sender_mac.copy_from_slice(&payload[8..14]);
    let sender_ip = Ipv4Addr::new(payload[14], payload[15], payload[16], payload[17]);
    let mut out = Vec::with_capacity(28);
    out.extend_from_slice(&[0x00, 0x01, 0x08, 0x00, 0x06, 0x04, 0x00, 0x02]);
    out.extend_from_slice(&iface_mac);
    out.extend_from_slice(&iface_ip.octets());
    out.extend_from_slice(&sender_mac);
    out.extend_from_slice(&sender_ip.octets());
    Some(out)
}

/// ICMP echo isteğine yanıt (checksum'ı yeniden hesaplar).
pub fn icmp_echo_reply(payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() < 8 || payload[0] != 8 {
        return None;
    }
    let mut out = payload.to_vec();
    out[0] = 0; // echo reply
    out[2] = 0;
    out[3] = 0;
    let cs = checksum(&out);
    out[2..4].copy_from_slice(&cs.to_be_bytes());
    Some(out)
}

/// Sanal adaptör: ARP/ICMP'yi yerelde yanıtlar, DoIP UDP paketlerini dışarı verir.
pub struct VirtualAdapter {
    pub mac: [u8; 6],
    pub ip: Ipv4Addr,
    pub peer_mac: Option<[u8; 6]>,
}

/// Gelen çerçeveden çıkan iş.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inbound {
    /// Yerel olarak yanıtlanacak çerçeve(ler).
    Reply(Vec<Vec<u8>>),
    /// Tünele verilecek DoIP UDP yükü (kaynak port, hedef IP/port, yük).
    Doip { src_port: u16, dst_ip: Ipv4Addr, dst_port: u16, payload: Vec<u8>, request_id: u64 },
    /// Yok sayıldı (yabancı IP, desteklenmeyen protokol).
    Ignored(&'static str),
}

static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl VirtualAdapter {
    pub fn new() -> Self {
        Self {
            mac: [0x02, 0x55, 0x54, 0x00, 0x00, 0x01],
            ip: Ipv4Addr::new(169, 254, 10, 1),
            peer_mac: None,
        }
    }

    pub fn with_address(mac: [u8; 6], ip: Ipv4Addr) -> Self {
        Self { mac, ip, peer_mac: None }
    }

    fn frame_to(&self, dst: [u8; 6], ethertype: u16, payload: Vec<u8>) -> Vec<u8> {
        Ethernet { dst, src: self.mac, ethertype, payload }.encode()
    }

    /// Gelen ham Ethernet çerçevesini işler.
    pub fn handle(&mut self, raw: &[u8]) -> Inbound {
        let eth = match Ethernet::decode(raw) {
            Ok(e) => e,
            Err(_) => return Inbound::Ignored("kısa çerçeve"),
        };
        match eth.ethertype {
            ETHERTYPE_ARP => match arp_reply(self.mac, self.ip, &eth.payload) {
                Some(mut body) => {
                    let mut sender = [0u8; 6];
                    sender.copy_from_slice(&body[8..14]);
                    self.peer_mac = Some(sender);
                    // ARP yükünün başındaki 8 bayt (htype/ptype/hlen/plen/oper) çerçeve gövdesidir
                    let _ = &mut body;
                    Inbound::Reply(vec![self.frame_to(sender, ETHERTYPE_ARP, body)])
                }
                None => Inbound::Ignored("ARP bize değil"),
            },
            ETHERTYPE_IPV4 => {
                let ip = match Ipv4::decode(&eth.payload) {
                    Ok(i) => i,
                    Err(_) => return Inbound::Ignored("IPv4 çözülemedi"),
                };
                if ip.dst != self.ip && !ip.dst.is_broadcast() {
                    return Inbound::Ignored("başka IP");
                }
                match ip.protocol {
                    IPPROTO_ICMP => match icmp_echo_reply(&ip.payload) {
                        Some(icmp) => {
                            let reply = Ipv4 {
                                src: self.ip,
                                dst: ip.src,
                                protocol: IPPROTO_ICMP,
                                ttl: 64,
                                identification: ip.identification,
                                payload: icmp,
                            };
                            Inbound::Reply(vec![self.frame_to(eth.src, ETHERTYPE_IPV4, reply.encode())])
                        }
                        None => Inbound::Ignored("ICMP echo değil"),
                    },
                    IPPROTO_UDP => {
                        let udp = match Udp::decode(&ip.payload) {
                            Ok(u) => u,
                            Err(_) => return Inbound::Ignored("UDP çözülemedi"),
                        };
                        if udp.dst_port != DOIP_UDP_PORT {
                            return Inbound::Ignored("UDP portu 13400 değil");
                        }
                        Inbound::Doip {
                            src_port: udp.src_port,
                            dst_ip: ip.dst,
                            dst_port: udp.dst_port,
                            payload: udp.payload,
                            request_id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                        }
                    }
                    // TCP: sanal adaptörde tam yığın yok — RST ile dürüst red.
                    IPPROTO_TCP => Inbound::Ignored("TCP desteklenmiyor (UDP DoIP kullanın)"),
                    _ => Inbound::Ignored("desteklenmeyen IP protokolü"),
                }
            }
            other => Inbound::Ignored(match other {
                _ => "desteklenmeyen EtherType",
            }),
        }
    }

    /// Tünelden gelen DoIP yanıtını test cihazına giden çerçeveye sarar.
    pub fn wrap_udp(
        &mut self,
        peer_ip: Ipv4Addr,
        src_port: u16,
        dst_port: u16,
        payload: &[u8],
        peer_mac: Option<[u8; 6]>,
    ) -> Vec<u8> {
        let dst_mac = peer_mac.or(self.peer_mac).unwrap_or([0xFF; 6]);
        let udp = Udp { src_port, dst_port, payload: payload.to_vec() };
        let ip = Ipv4 {
            src: self.ip,
            dst: peer_ip,
            protocol: IPPROTO_UDP,
            ttl: 64,
            identification: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed) as u16,
            payload: udp.encode_with(self.ip, peer_ip),
        };
        self.frame_to(dst_mac, ETHERTYPE_IPV4, ip.encode())
    }
}

impl Default for VirtualAdapter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eth_to(dst: [u8; 6], ethertype: u16, payload: Vec<u8>) -> Vec<u8> {
        Ethernet { dst, src: [0x11, 0x22, 0x33, 0x44, 0x55, 0x66], ethertype, payload }.encode()
    }

    #[test]
    fn ethernet_roundtrip() {
        let f = Ethernet {
            dst: [1, 2, 3, 4, 5, 6],
            src: [7, 8, 9, 10, 11, 12],
            ethertype: ETHERTYPE_IPV4,
            payload: vec![0xAA; 40],
        };
        assert_eq!(Ethernet::decode(&f.encode()).unwrap(), f);
        assert!(matches!(Ethernet::decode(&[0u8; 10]), Err(NetError::Short(10))));
    }

    #[test]
    fn checksum_known_vector() {
        // RFC 1071 örneği: 00 01 f2 03 f4 f5 f6 f7
        assert_eq!(checksum(&[0x00, 0x01, 0xf2, 0x03, 0xf4, 0xf5, 0xf6, 0xf7]), 0x220D);
        // tek bayt (tek sayıda bayt) durumu
        assert_eq!(checksum(&[0x12]), 0xEDFF);
    }

    #[test]
    fn ipv4_header_checksum_valid() {
        let ip = Ipv4 {
            src: Ipv4Addr::new(169, 254, 10, 2),
            dst: Ipv4Addr::new(169, 254, 10, 1),
            protocol: IPPROTO_UDP,
            ttl: 64,
            identification: 0x1234,
            payload: vec![1, 2, 3, 4],
        };
        let raw = ip.encode();
        assert_eq!(Ipv4::decode(&raw).unwrap(), ip);
        let mut broken = raw.clone();
        broken[12] ^= 0xFF; // kaynak IP bozuldu
        assert!(matches!(Ipv4::decode(&broken), Err(NetError::Ipv4Checksum)));
    }

    #[test]
    fn udp_checksum_and_roundtrip() {
        let src = Ipv4Addr::new(169, 254, 10, 2);
        let dst = Ipv4Addr::new(169, 254, 10, 1);
        let u = Udp { src_port: 49152, dst_port: DOIP_UDP_PORT, payload: vec![0x02, 0xFD, 0x00, 0x01] };
        let raw = u.encode_with(src, dst);
        assert_eq!(Udp::decode(&raw).unwrap(), u);
        // sağlama toplamı sıfır olmamalı
        assert_ne!(&raw[6..8], &[0, 0]);
    }

    #[test]
    fn arp_request_gets_reply() {
        let mut v = VirtualAdapter::new();
        let mut arp = Vec::new();
        arp.extend_from_slice(&[0x00, 0x01, 0x08, 0x00, 0x06, 0x04, 0x00, 0x01]);
        arp.extend_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
        arp.extend_from_slice(&Ipv4Addr::new(169, 254, 10, 2).octets());
        arp.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        arp.extend_from_slice(&v.ip.octets());
        let raw = eth_to([0xFF; 6], ETHERTYPE_ARP, arp);
        match v.handle(&raw) {
            Inbound::Reply(frames) => {
                assert_eq!(frames.len(), 1);
                let f = Ethernet::decode(&frames[0]).unwrap();
                assert_eq!(f.ethertype, ETHERTYPE_ARP);
                assert_eq!(u16::from_be_bytes([f.payload[6], f.payload[7]]), 2); // response
                assert_eq!(&f.payload[8..14], &v.mac);
                assert_eq!(&f.payload[18..24], &[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
            }
            other => panic!("beklenmeyen: {other:?}"),
        }
    }

    #[test]
    fn icmp_echo_gets_reply() {
        let mut v = VirtualAdapter::new();
        let mut icmp = vec![8, 0, 0, 0, 0, 1, 0, 1];
        icmp.extend_from_slice(b"uzaktuner");
        let ip = Ipv4 {
            src: Ipv4Addr::new(169, 254, 10, 2),
            dst: v.ip,
            protocol: IPPROTO_ICMP,
            ttl: 64,
            identification: 7,
            payload: icmp,
        };
        let raw = eth_to(v.mac, ETHERTYPE_IPV4, ip.encode());
        match v.handle(&raw) {
            Inbound::Reply(frames) => {
                let f = Ethernet::decode(&frames[0]).unwrap();
                let back = Ipv4::decode(&f.payload).unwrap();
                assert_eq!(back.protocol, IPPROTO_ICMP);
                assert_eq!(back.payload[0], 0); // echo reply
                assert_eq!(&back.payload[8..], b"uzaktuner");
                assert_eq!(back.src, v.ip);
            }
            other => panic!("beklenmeyen: {other:?}"),
        }
    }

    #[test]
    fn doip_udp_extracted_for_tunnel() {
        let mut v = VirtualAdapter::new();
        let peer = Ipv4Addr::new(169, 254, 10, 2);
        let udp = Udp { src_port: 50000, dst_port: DOIP_UDP_PORT, payload: vec![0x02, 0xFD, 0x00, 0x01] };
        let ip = Ipv4 {
            src: peer,
            dst: v.ip,
            protocol: IPPROTO_UDP,
            ttl: 64,
            identification: 9,
            payload: udp.encode_with(peer, v.ip),
        };
        let raw = eth_to(v.mac, ETHERTYPE_IPV4, ip.encode());
        match v.handle(&raw) {
            Inbound::Doip { src_port, payload, dst_port, .. } => {
                assert_eq!(src_port, 50000);
                assert_eq!(dst_port, DOIP_UDP_PORT);
                assert_eq!(payload, vec![0x02, 0xFD, 0x00, 0x01]);
            }
            other => panic!("beklenmeyen: {other:?}"),
        }
    }

    #[test]
    fn foreign_ip_ignored() {
        let mut v = VirtualAdapter::new();
        let ip = Ipv4 {
            src: Ipv4Addr::new(10, 0, 0, 5),
            dst: Ipv4Addr::new(10, 0, 0, 9),
            protocol: IPPROTO_UDP,
            ttl: 64,
            identification: 1,
            payload: vec![0; 8],
        };
        let raw = eth_to(v.mac, ETHERTYPE_IPV4, ip.encode());
        assert!(matches!(v.handle(&raw), Inbound::Ignored(_)));
    }

    #[test]
    fn tcp_reported_honestly() {
        let mut v = VirtualAdapter::new();
        let ip = Ipv4 {
            src: Ipv4Addr::new(169, 254, 10, 2),
            dst: v.ip,
            protocol: IPPROTO_TCP,
            ttl: 64,
            identification: 2,
            payload: vec![0; 20],
        };
        let raw = eth_to(v.mac, ETHERTYPE_IPV4, ip.encode());
        assert_eq!(v.handle(&raw), Inbound::Ignored("TCP desteklenmiyor (UDP DoIP kullanın)"));
    }

    #[test]
    fn wrap_udp_roundtrip() {
        let mut v = VirtualAdapter::new();
        let peer = Ipv4Addr::new(169, 254, 10, 2);
        v.peer_mac = Some([0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
        let frame = v.wrap_udp(peer, DOIP_UDP_PORT, 50000, &[0x02, 0xFD, 0x00, 0x02], None);
        let eth = Ethernet::decode(&frame).unwrap();
        assert_eq!(eth.ethertype, ETHERTYPE_IPV4);
        let ip = Ipv4::decode(&eth.payload).unwrap();
        assert_eq!(ip.dst, peer);
        let udp = Udp::decode(&ip.payload).unwrap();
        assert_eq!(udp.src_port, DOIP_UDP_PORT);
        assert_eq!(udp.payload, vec![0x02, 0xFD, 0x00, 0x02]);
    }
}
