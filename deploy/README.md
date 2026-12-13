# Uzak Tuner relay — dağıtım

Bu klasör relay'in üretim paketini içerir. **Operatör ve ajan Windows'ta çalışır**; imaja yalnız
relay girer (durumsuz, ~20 MB imaj, 256 MB bellek sınırı yeterli).

```
deploy/
├── relay/
│   ├── Dockerfile           # çok aşamalı derleme (rust:1-slim → debian:12-slim)
│   ├── docker-compose.yml    # Linux sunucu / TrueNAS SCALE "Custom App"
│   └── .env.example
└── nginx/
    └── uzak-tuner.conf       # TLS'i nginx sonlandırır (wss ters vekil)
```

---

---

## 0. İmaj yoksa uygulama listede görünmez

TrueNAS "Apps" listesinde relay'i göremezsiniz çünkü **henüz bir imaj yok**; uygulama ancak
`image:` satırındaki imaj çekilebilir olduğunda kurulur. İki yol var:

### A) TrueNAS üzerinde doğrudan derle (registry gerekmez) — en hızlı

TrueNAS kabuğunda (root):

```bash
# 1) Kaynağı çek (dataset yolunu kendine göre değiştir)
mkdir -p /mnt/tank/apps && cd /mnt/tank/apps
git clone https://github.com/sadred/uzak-tuner.git
cd uzak-tuner

# 2) İmajı derle (ilk seferde rust imajı iner: ~1 GB, 5-10 dk)
docker build -f deploy/relay/Dockerfile -t uzak-tuner-relay:0.1.0 .

# 3) Doğrula
docker images | grep uzak-tuner-relay
docker run --rm -p 127.0.0.1:18787:8787 uzak-tuner-relay:0.1.0 &
sleep 2 && curl -s http://127.0.0.1:18787/health && docker stop $(docker ps -q --filter ancestor=uzak-tuner-relay:0.1.0)
```

Sonra Custom App YAML'ında `image: uzak-tuner-relay:0.1.0` yazın (registry'den çekmez, yerel imajı kullanır).
Güncelleme: `git pull && docker build -t uzak-tuner-relay:0.1.1 .` → YAML'da etiketi değiştir → *Update*.

### B) GitHub Actions + ghcr (imaj her push'ta hazır olur)

Workflow dosyası `.github/workflows/relay-image.yml` repoda; ancak `gh` token'ında **`workflow`**
scope'u olmadığı için bu dosya şu an repoya gönderilemedi. Bir kez şunu çalıştırın:

```bash
gh auth refresh -h github.com -s workflow
```

Sonra workflow commit'lenip push edilir, Actions imajı `ghcr.io/sadred/uzak-tuner-relay:latest`
olarak yayınlar. TrueNAS YAML'ında `image: ghcr.io/sadred/uzak-tuner-relay:latest` kullanın.
İmaj **private** doğar: GitHub → Packages → *uzak-tuner-relay* → Package settings → **Public**
yapın (yoksa TrueNAS çekerken kimlik doğrulama ister).

## 0b. nginx yerine nginx-proxy-manager (NPM) kullanıyorsanız

NPM bir **konteynerdir**: içindeki `127.0.0.1` host loopback'i değildir. Bu yüzden:

1. Relay'i LAN IP'ye yayın: `ports: "192.168.1.10:8787:8787"` (kendi TrueNAS IP'n).
2. NPM → *Hosts → Proxy Hosts → Add*:
   - Domain: `relay.denizligaraj.com`
   - Scheme: `http` · Forward Hostname/IP: `192.168.1.10` · Forward Port: `8787`
   - **Websockets Support: açık**
   - SSL: *Request a new certificate*, Force SSL açık
3. *Advanced* sekmesine yapıştır:
   ```nginx
   proxy_read_timeout 3600s;
   proxy_send_timeout 3600s;
   proxy_buffering off;
   proxy_request_buffering off;
   client_max_body_size 0;
   ```
4. Doğrula: `curl -s https://relay.denizligaraj.com/health` → `ok`

`deploy/nginx/uzak-tuner.conf` bu durumda **kullanılmaz** (host'ta nginx varsa kullanılır).

## 1. İmajı üretme

### a) GitHub Actions ile (yerelde Docker gerekmez) — önerilen

`.github/workflows/relay-image.yml` her `main` push'unda ve etiketlerde imajı derleyip
`ghcr.io/<kullanıcı>/uzak-tuner-relay` deposuna iter. İlk push'tan sonra paket görünürlüğünü
GitHub → Packages → *Package settings* → **Public** yapın (TrueNAS kimlik bilgisi istemesin).

Elle tetikleme: Actions → *relay-image* → Run workflow (`tag` girdisi: `0.1.0`).

### b) Kendi makinenizde

```bash
cd <repo kökü>
docker build -f deploy/relay/Dockerfile -t uzak-tuner-relay:0.1.0 .
docker run --rm -p 127.0.0.1:8787:8787 uzak-tuner-relay:0.1.0
curl -s http://127.0.0.1:8787/health      # → ok
```

### c) Docker'sız (TrueNAS'ta VM/jail, Raspberry Pi vb.)

```bash
cargo build --release --locked --bin ut-relay     # tek dosya: target/release/ut-relay
UT_RELAY_ADDR=0.0.0.0:8787 ./ut-relay
```
Bu makinede doğrulandı: `release` derlemesi 1,4 MB tek ikili üretiyor, `/health` → `200 ok`,
`ut-relay --healthcheck` → 0.

---

## 2. TrueNAS SCALE (24.10+ / Docker tabanlı)

1. **Apps → Discover Apps → Custom App** (ya da *Install via YAML*).
2. YAML alanına `deploy/relay/docker-compose.yml` içeriğini yapıştırın; şunları düzenleyin:
   - `image:` → `ghcr.io/<kullanıcı>/uzak-tuner-relay:0.1.0`
   - `ports:` → **`127.0.0.1:8787:8787`** (TrueNAS'ta `.env` yok, bu satırı elle sabitleyin:
     varsayılanı `127.0.0.1` yaptım ama yine de kontrol edin — `0.0.0.0` yazarsa relay internete açılır)
3. **Install**. İlk açılışta `docker pull` ghcr'dan imajı çeker.
4. Doğrulama (TrueNAS kabuğundan):
   ```bash
   docker ps --filter name=uzak-tuner-relay        # STATUS: (healthy)
   curl -s http://127.0.0.1:8787/health            # ok
   ```
5. Güncelleme: yeni etiketle `image:` satırını değiştir → *Edit* → *Update*.
   Relay durumsuz olduğu için güncelleme yalnız **aktif lobileri** düşürür; müşteri kodunu
   yeniden üretmek gerekir.

> **Not:** Relay lobileri RAM'de tutar (kalıcı birim yok). Bu bilinçli: VIN/oturum verisi diske
> yazılmaz. Yeniden başlatmada aktif eşleşmeler düşer, tamamlanmış hiçbir şey kaybolmaz.

---

## 3. nginx (TLS sonlandırma)

`deploy/nginx/uzak-tuner.conf` dosyası **`relay.denizligaraj.com`** için hazır. Yalnız sertifika
yollarını kendi kurulumunuza göre doğrulayın:

```bash
sudo cp deploy/nginx/uzak-tuner.conf /etc/nginx/conf.d/uzak-tuner.conf
sudo nginx -t && sudo systemctl reload nginx
curl -s https://relay.denizligaraj.com/health     # ok
```

### Hangi portlar açılacak?

| Port | Yön | Gerekli mi | Ne için |
|---|---|---|---|
| **443/tcp** | dışarı | **zorunlu** | `wss://` tüneli (nginx TLS sonlandırır) |
| **80/tcp** | dışarı | önerilir | Let's Encrypt HTTP-01 doğrulaması + 301 yönlendirme |
| 8787/tcp | yalnız yerel | **dışarı AÇILMAZ** | relay konteyneri; nginx `127.0.0.1:8787`'ye proxy'ler |
| 8788+ | — | gerekmiyor | sadece relay kendi TLS'ini açacaksa |

### Port zinciri (Docker tarafı)

```
istediğin yer:  wss://relay.denizligaraj.com:443  →  nginx  →  127.0.0.1:8787  →  konteyner:8787
                                (dış dünya)                    (host loopback)      (UT_RELAY_ADDR)
```

- **Konteyner içi:** relay `UT_RELAY_ADDR=0.0.0.0:8787` dinler (bu "dışarı açık" demek değil; konteyner ağı).
- **Host'a yayın:** `ports: 127.0.0.1:8787:8787` → yalnız o makinenin kendisi erişebilir.
- **Dışarı:** sadece `443` (nginx). `8787` internete kapalı.

- Relay ile nginx **aynı makinede ve nginx host'ta çalışıyorsa**: `127.0.0.1:8787:8787` doğru seçim.
- nginx **başka makinedeyse**: `UT_BIND=<TrueNAS LAN IP>` yapın ve 8787'yi **yalnız nginx IP'sine** açın
  (`iptables -A INPUT -p tcp --dport 8787 -s <nginx-ip> -j ACCEPT`), internete asla.
- **nginx de bir konteynerse** (TrueNAS'ta ayrı app): konteyner içindeki `127.0.0.1` host loopback'i
  değildir. İki seçenek:
  1. Relay'i LAN IP'ye yayınla: `ports: "192.168.1.10:8787:8787"` ve nginx'te `proxy_pass http://192.168.1.10:8787;`
  2. İkisini aynı Docker ağına al: compose'a `networks: [tunnel]` ekle, nginx'te `proxy_pass http://uzak-tuner-relay:8787;`
- UDP gerekmez (DoIP UDP yalnız operatör ile ajan arasındaki tünel içinde; relay UDP dinlemez).

Kritik satırlar (neden):
| Ayar | Neden |
|---|---|
| `proxy_read_timeout 3600s` | Kodlama oturumu saatlerce sürebilir; varsayılan 60 s bağlantıyı koparır |
| `proxy_buffering off` + `proxy_request_buffering off` | Binary tünel akışı; tamponlama gecikme ve bellek şişmesi yapar |
| `client_max_body_size 0` | ECU firmware blokları megabayt mertebesinde |
| `gzip off` | Çerçeveler zaten 4 KiB dolgulu; sıkıştırma CPU yakar |

Cloudflare kullanacaksanız: **Proxy açık** olabilir (WebSocket desteklenir) ama SSL modu
**Full (strict)** olmalı; *Flexible* modu sonsuz yönlendirme döngüsü ve downgrade'e yol açar.
Cloudflare'in 100 s idle zaman aşımı vardır → relay 30 s'de bir ping attığı için sorun çıkmaz.

---

## 4. İstemcileri yönlendirme

Derleme gerektirmeden:

```powershell
# Windows operatörü
setx UT_RELAY_URL "wss://relay.denizligaraj.com/ws"
# ajan (müşteri PC'sinde, kurulum betiğine gömün)
setx UT_RELAY_URL "wss://relay.denizligaraj.com/ws"
```

Öncelik: `--relay <url>` bayrağı > `UT_RELAY_URL` > derleme varsayılanı (`ws://127.0.0.1:8787/ws`).

Kendinden imzalı/özel CA kullanıyorsanız istemciye CA'yı verin:

```powershell
setx UT_CA_FILE "C:\ProgramData\UzakTuner\ca.pem"
```

---

## 5. Sağlık izleme

- Docker/TrueNAS: imajın `HEALTHCHECK`'i `ut-relay --healthcheck` çalıştırır (kabuk aracı gerekmez).
- Dış izleme: `GET https://relay.denizligaraj.com/health` → `200 ok`.
- Relay günlüğü: `docker logs -f uzak-tuner-relay`.

---

## 6. Sorun giderme

| Belirti | Olası neden |
|---|---|
| `404 Not Found` (WS el sıkışmasında) | nginx `location /ws` yerine `/`'a düşüyor; `proxy_pass` sonunda yol olmamalı (`http://127.0.0.1:8787`) |
| Bağlantı 60 s'de kopuyor | `proxy_read_timeout` ayarlanmamış |
| `HTTP error: 426 Upgrade Required` | nginx `Upgrade`/`Connection` başlıklarını geçirmiyor |
| Handshake sonrası veri akmıyor | `proxy_buffering on`; kapatın |
| `container unhealthy` | `/health` 200 dönmüyor: relay portu `UT_RELAY_ADDR` ile uyuşmuyor |
| İstemci `invalid peer certificate` | Sertifika zinciri eksik ya da `UT_CA_FILE` yanlış |
