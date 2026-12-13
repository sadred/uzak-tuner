# Uzak Tuner — KOD HARİTASI

Ürün: Safe Tuner v0.2.12 analizinden bağımsız yazılan **kendi uzak teşhis ürünümüz**.
Amaç: teknisyen PC'sindeki ODIS/VCTool'u, müşteri PC'sindeki VCI adaptörüyle konuşturmak —
USB taşımadan, yalnız API (D-PDU / J2534 / DoIP) seviyesinde.

## Katman şeması

```
┌──────────────────────────── Operator (Windows) ────────────────────────────┐
│  GUI (egui)  ──►  session  ──►  secure(FramedStream)  ──►  relay client     │
│      ▲                 ▲                                                   │
│      │           dpdu-proxy DLL (PDUAPI_Remote, 29 export)                 │
│      │           j2534-proxy DLL (PassThru_Remote, 15 export)              │
└──────┼───────────────────────────┬─────────────────────────────────────────┘
       │                            │  WSS (opaque binary)
       │                    ┌───────▼────────┐
       │                    │  ut-relay      │  lobi eşleştirme, resume, forward
       │                    └───────┬────────┘
┌──────┴───────────────────────────▼───────── Agent (Windows/macOS) ─────────┐
│  secure ──► session ──► transport::{dpdu, j2534, doip, kdcan, vas6154}     │
│                              │                                             │
│                    dpdu-helper (x86/x64, stdin/stdout IPC)                 │
│                    j2534-helper (x86/x64)                                  │
│                              ▼                                             │
│                    vendor PDUAPI_VW.dll / PassThru DLL / araç gateway      │
└────────────────────────────────────────────────────────────────────────────┘
```

## Crate'ler (bu depo)

| Crate | Görev | Durum |
|---|---|---|
| `crates/protocol` | Yol/sır/kod, relay JSON mesajları, uygulama mesajları, `Frame` kodeği | **bitti** (8 test) |
| `crates/secure` | TLS 1.3 (geçici self-signed) + exporter bağlı HMAC kanıtı + çerçeveli akış | **bitti** (2 test) |
| `crates/relay` | Lobi sunucusu: create/join/resume, binary forward, housekeeping, `/health` | **bitti** (2 test) |
| `crates/cli` | `uzak-tuner operator|agent|selftest` + `WsIo` (WS↔bayt akışı) | **bitti** |
| `crates/dpdu-api` | ISO 22900-2 tipleri + `UTR1` RPC kodeği + `local` (127.0.0.1:27900 çerçeveli bloklayan istemci) | **bitti** (6 test) |
| `crates/dpdu-proxy` | `PDUAPI_Remote_x64.dll` (cdylib, **29 export** doğrulandı) — `refs/pdu_api.h` ile `repr(C)` marshal, `127.0.0.1:27900` RPC | **bitti (ABI aday)** + `examples/pdu-probe` |
| `crates/j2534-proxy` | `PassThru_Remote_x64.dll` — **14 export** (referansla birebir), `PASSTHRU_MSG` 4152 B | **bitti** (3 test) |
| `crates/fake-passthru` | `fake_passthru.dll` — ISO15765 kanalı + UDS yanıtı veren sahte PassThru | **bitti** |
| `crates/doip` | ISO 13400-2 çerçeve kodeği (başlık, RA, tanı mesajı, ACK/NACK, araç kimlik) | **bitti** (7 test) |
| `crates/l2net` | Sanal adaptör beyni: Ethernet/ARP/IPv4/UDP/ICMP kodeği + `VirtualAdapter` (LAN yerelde, DoIP UDP tünele) | **bitti** (10 test) |
| `crates/l2net::wintun` | `wintun.dll` FFI (11 işlev) — gerçek sürücü kurmadan yüklenir, `--dry-run` ile raporlanır | **bitti** (3 test) |
| `crates/driver` | D-PDU root XML kurulum/geri alma (alias/mask) + registry (`HKLM\SOFTWARE\D-PDU API`) | **bitti** (9 test) |
| `crates/dpdu-abi` | ISO 22900-2 `repr(C)` tipleri (proxy + ajan + sahte vendor paylaşır) | **bitti** (2 test) |
| `crates/agent` | Provider keşfi + **PE bitlik** + vendor DLL yükleme; `dispatch` ile CLL→Connect→ComPrimitive→Event→IoCtl yolu | **bitti** (5 test) |
| `crates/fake-vendor` | `fake_pduapi.dll` — donanımsız zincir testi için sahte D-PDU runtime (x64 + x86) | **bitti** |
| `crates/helper` | `ut-dpdu-helper.exe` — **32-bit** vendor DLL'leri için yardımcı süreç (stdin/stdout IPC v2) | **bitti** |

## Bağlaşım tablosu (kırılma noktaları)

| Bağlaşım | Tanım yeri | Tüketiciler |
|---|---|---|
| Relay JSON alan adları (`type`, `protocol_version`, `route`, `resume_verifier`) | `protocol::RelayClientMsg` | relay sunucusu, operator, agent |
| `RELAY_PROTOCOL_VERSION = 1` | `protocol` | relay + iki istemci (birlikte güncellenir) |
| `APP_PROTOCOL_VERSION = 1` | `protocol` | `secure::handshake` (SecureHello içinde taşınır) |
| `ROUTE_LEN = 10`, alfabe `A-Z2-9` (I,O,0,1 yok) | `protocol::ROUTE_ALPHABET` | kod üretimi, kod ayrıştırma, relay doğrulaması |
| Pairing kodu biçimi `5'li gruplar`, 10+52 karakter | `format_pairing_code` / `parse_pairing_code` | GUI'de gösterim, agent'ta ayrıştırma |
| `FRAME_MAGIC = "UTP1"`, başlık 19 bayt, `PAD_BUCKET = 4096` | `protocol::Frame` | iki tarafın çerçeve kodeği |
| Exporter etiketi `EXPORTER-uzak-tuner-auth-v1` + kanıt öneki `ut-auth-v1|` | `secure` | TLS sonrası kimlik doğrulama |
| ALPN `uzak-tuner/1` | `secure::tls_pair` | TLS el sıkışması |
| `127.0.0.1:27900` (D-PDU yerel RPC) | planlı `dpdu-proxy` | ODIS ↔ proxy DLL |
| Registry `HKLM\SOFTWARE\D-PDU API` → `Root File` | planlı `driver_install` | ODIS/VCTool provider seçimi |
| `VW_D_PDU_API_OE` / `VW_D_PDU_API_OS` / `REMOTE_UDS_D_PDU_API` alias adları | planlı `driver_install` | ODIS-E / ODIS-S / VCTool |
| `PassThruSupport.04.04\<ad>` | planlı `j2534-proxy` | J2534 uygulamaları |
| VAS5054→6154 resource/IOCTL tabloları (77/160, 78/161, 5/5/1, 6/6/5, 7/7/16, 134/28/14) | planlı `dpdu_compat` | ODIS'e VAS6154A kimliği |

## Akış (mutlu yol)

1. Operator `CreateLobby` → relay `LobbyCreated{route}` → pairing kodu ekranda.
2. Müşteri kodu Agent'a yapıştırır → `JoinLobby{route}` → relay iki tarafa `PeerJoined`.
3. WebSocket tünele devredilir; TLS 1.3 el sıkışması (ALPN `uzak-tuner/1`).
4. Her iki taraf `SecureHello` (nonce) → `AuthProof` (HMAC: sır + yol + iki nonce + exporter).
5. Uygulama mesajları `Frame` (sıra + 4 KiB dolgu) içinde akar: `agent_devices`, `uds_request/response`, `dpdu_request/response`.
6. D-PDU fazında: ODIS → `PDUAPI_Remote.dll` → `127.0.0.1:27900` RPC → TLS tünel → Agent → vendor DLL.

## Değişiklik öncesi kontrol listesi

- Tel üstü alan adı/sürüm değiştiyse: `protocol` + relay + iki istemci **birlikte** güncellenir; eski sürüm reddedilir.
- `Frame` başlığı değiştiyse: iki tarafın `try_decode`'u aynı olmalı; dolgu boyutu yalnız `PAD_BUCKET`.
- Kanıt hesabı değiştiyse (etiket/önek/sıra): `secure::compute_proof` tek doğruluk kaynağı; testte yanlış sır senaryosu kırmızıya dönmeli.
- Registry alias'ları veya DLL adları değiştiyse: `driver install/restore` ve ODIS/VCTool doğrulaması birlikte yapılır.

## Komutlar

```bash
# tüm testler
cargo test --workspace
# uçtan uca (relay+operator+agent, tek süreç)
cargo run --release -p ut-cli -- selftest --pings 10
# uzak D-PDU yolu: yerel proxy soketi -> tünel -> ajan
bash dpdu-e2e.sh          # yerel RPC -> tünel -> ajan
bash proxy-e2e.sh         # GERÇEK proxy DLL (29 export) sondası
bash drivers-demo.sh      # root XML kurulum + birebir geri alma demosu
bash vendor-e2e.sh        # TAM ZİNCİR: proxy DLL -> tünel -> ajan -> vendor DLL (x64)
bash helper-e2e.sh        # 32-bit yol: ajan(x64) -> helper(x86) -> vendor DLL(x86)
bash abi-e2e.sh           # C ABI: refs/abi-harness.exe (pdu_api.h yapılarıyla) -> DLL -> zincir
bash uds-e2e.sh           # UDS: C harness -> DLL -> tünel -> ajan -> vendor (22 F1 90 -> 62 F1 90 + VIN)
bash j2534-e2e.sh         # J2534: C harness -> PassThru_Remote -> tünel -> ajan -> sahte PassThru
bash wss-e2e.sh           # TLS: relay kendi sertifikasıyla wss, istemci özel CA ile doğrular
bash remote-e2e.sh        # CANLIDA: C harness -> proxy -> tünel -> wss://relay.denizligaraj.com -> ajan -> vendor
bash resume-e2e.sh        # kopmada devam: operatör ölür, ajan bekler, KURTARMA ile dönülür
bash doip-e2e.sh          # DoIP: istemci -> operatör varlığı (13450) -> tünel -> ajan -> sahte geçit (13451)
./target/debug/uzak-tuner.exe net-adapter --selftest      # sanal adaptör boru hattı (sürücüsüz)
./target/debug/uzak-tuner.exe net-adapter --dll refs/wintun/wintun.dll   # FFI + sürücü durumu
uzak-tuner vendor-probe --dll X.dll [--helper ut-dpdu-helper.exe]   # vendor DLL'ini doğrudan sına
uzak-tuner agent ... --helper auto   # kurulu farklı bitlikte provider'ı otomatik helper'a ver
uzak-tuner fake-doip --listen 127.0.0.1:13451 --vin WVWZZZ1JZXW000001
uzak-tuner doip-client --addr 127.0.0.1:13450 --uds 22F190
uzak-tuner devices        # kayıtlı D-PDU provider'ları + bitlik + var/yok
uzak-tuner drivers status # kayıtlı D-PDU root ve provider'lar
uzak-tuner drivers install --dll <yol>   # yönetici gerekir (HKLM)
cargo run -p ut-cli -- dpdu-client --dpdu-connect 127.0.0.1:27900
# export tablosu doğrulama (MSYS'te -nologo -exports kullan)
dumpbin -nologo -exports target/debug/PDUAPI_Remote_x64.dll
# ayrı süreçlerde
cargo run -p ut-relay                       # 0.0.0.0:8787
cargo run -p ut-cli -- operator --relay ws://127.0.0.1:8787/ws
cargo run -p ut-cli -- agent --relay ws://127.0.0.1:8787/ws --code <KOD>
```


## Dağıtım (relay)

| Dosya | İş |
|---|---|
| `deploy/relay/Dockerfile` | Çok aşamalı derleme; yalnız `ut-relay` ikilisi, non-root (uid 10001), `HEALTHCHECK` kabuk aracı kullanmaz |
| `deploy/relay/docker-compose.yml` | Linux/TrueNAS Custom App; `read_only`, `no-new-privileges`, 256 MB limit, log rotasyonu |
| `deploy/relay/.env.example` | `UT_IMAGE`, `UT_BIND` (öneri: `127.0.0.1`), `UT_PORT` |
| `deploy/nginx/uzak-tuner.conf` | TLS sonlandırma + `Upgrade`/`Connection`, `proxy_read_timeout 3600s`, tamponlama kapalı |
| `deploy/README.md` | GitHub Actions ile imaj, TrueNAS adımları, istemci yönlendirme, sorun giderme tablosu |
| `.github/workflows/relay-image.yml` | ghcr.io'ya otomatik imaj (yerelde Docker gerekmez) |

**Üretim adresi:** `wss://relay.denizligaraj.com/ws` (CLI varsayılanı). nginx `deploy/nginx/uzak-tuner.conf` bu alan adı için hazır; dışarıya yalnız **443** (ve ACME için **80**), relay portu **8787 dışarı kapalı**.

İzleme: `GET /health` → `ok`, `GET /status` → `{"version","uptime_s","lobbies","paired"}` JSON. Sürüm `UT_RELAY_VERSION` ile ezilir (imaj etiketiyle eşleşsin).

Relay ortam değişkenleri: `UT_RELAY_ADDR` (varsayılan `0.0.0.0:8787`), `UT_RELAY_TLS_CERT`/`UT_RELAY_TLS_KEY`
(verilirse relay kendi TLS'ini açar), `UT_RELAY_HEALTH_ADDR` (`--healthcheck` için).
İstemci: `--relay` > `UT_RELAY_URL` > derleme varsayılanı; özel CA için `UT_CA_FILE`.

## Oturum dayanıklılığı

| Öğe | Davranış |
|---|---|
| `KURTARMA: <kod>\|<verifier>` | Operatör her açılışta basar; saklanırsa kopmada aynı lobiye dönülür |
| `operator --resume "<kod>\|<verifier>"` | Aynı lobiye yeniden bağlanır (relay `ResumeLobby`) |
| `agent` (varsayılan) | Kanal koparsa 2/4/8/16 s bekleyip 5 kez yeniden bağlanır; vendor DLL yeniden yüklenmez |
| `agent --once` | Tek oturum: kopmada çıkar (betikler/testler bunu kullanır) |

Relay `ResumeLobby` doğrulaması düzeltildi: istemci 64 hex **verifier** gönderir, relay eskiden
token metnini yeniden hash'leyip hiç eşleşmiyordu.

## GUI (egui / eframe 0.31)

| Komut | Ne yapar |
|---|---|
| `uzak-tuner operator --gui` | Operatör penceresi: lobi açar, kod + kurtarma gösterir, **2 s kalp atışı** ile RTT grafiği, mod listesi karşı tarafın envanterine göre, günlük |
| `uzak-tuner agent --gui [--code KOD]` | Ajan penceresi: kod yapıştır → bağlan, adaptör envanteri otomatik, uyku engelleme + Update duraklatma |
| `--theme` | (kod içinde) Sistem / Açık / Koyu — varsayılan Windows teması |

- Derleme: `cargo build -p ut-cli --features gui` (varsayılan derlemede eframe girmez).
- Oturum mantığı **aynı** `operator_session` / `agent_session`; GUI yalnız `OperatorEvent` dinler.
- **eframe 0.31'e sabit**: 0.38'de `App::update` yerine `App::ui` var, `TopBottomPanel` kaldırılmış — API uyuşmazlığı derlemeyi düşürüyor.
- Mod uygunluğu: sağlayıcı **varsa** D-PDU seçilebilir (bitlik uymazsa ajan x86 helper ile yükler); DoIP için `--doip-target`, J2534 için kayıtlı PassThru gerekir.
