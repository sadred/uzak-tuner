#!/bin/sh
# TrueNAS (veya herhangi bir Linux) üzerinde relay imajını derler ve doğrular.
# Kullanım (root):
#   sh deploy/relay/build-on-nas.sh            # varsayılan: /mnt/tank/apps/uzak-tuner, etiket 0.1.0
#   DIR=/mnt/pool/apps/uzak-tuner TAG=0.1.1 sh deploy/relay/build-on-nas.sh
set -eu

REPO="${REPO:-https://github.com/sadred/uzak-tuner.git}"
DIR="${DIR:-/mnt/tank/apps/uzak-tuner}"
TAG="${TAG:-0.1.0}"
IMAGE="uzak-tuner-relay:${TAG}"
TEST_PORT="${TEST_PORT:-18787}"

say() { printf '\n=== %s\n' "$*"; }
die() { printf '\n!!! %s\n' "$*" >&2; exit 1; }

say "1/6 Ortam kontrolü"
command -v git >/dev/null 2>&1 || die "git yok. Alternatif: tarball indir (aşağıdaki nota bak)."
if command -v docker >/dev/null 2>&1; then
    DOCKER="docker"
elif sudo -n docker version >/dev/null 2>&1; then
    DOCKER="sudo docker"
else
    die "docker bulunamadı. TrueNAS 24.10+ gerekir; 25.x'te 'sudo docker' deneyin."
fi
echo "docker: $($DOCKER version --format '{{.Server.Version}}' 2>/dev/null || echo '?')"
echo "mimari: $(uname -m)"
case "$(uname -m)" in
    x86_64|amd64) : ;;
    aarch64|arm64) echo "UYARI: ARM — build --platform linux/arm64 gerekebilir." ;;
    *) echo "UYARI: bilinmeyen mimari." ;;
esac
FREE=$(df -m "$(dirname "$DIR")" 2>/dev/null | awk 'NR==2{print $4}')
[ -n "${FREE:-}" ] && echo "boş alan: ${FREE} MB (en az 4096 MB önerilir)"

say "2/6 Kaynak"
if [ -d "$DIR/.git" ]; then
    cd "$DIR" && git fetch -q origin && git reset -q --hard origin/$(git rev-parse --abbrev-ref HEAD)
    echo "güncellendi: $DIR"
else
    mkdir -p "$(dirname "$DIR")"
    git clone --depth 1 "$REPO" "$DIR"
    cd "$DIR"
fi

say "3/6 İmaj derleniyor (ilk seferde rust imajı iner, 5-15 dk)"
$DOCKER build -f deploy/relay/Dockerfile -t "$IMAGE" .

say "4/6 İmaj bilgisi"
$DOCKER images "$IMAGE" --format '{{.Repository}}:{{.Tag}}  {{.Size}}'

say "5/6 Duman testi (geçici konteyner, port ${TEST_PORT})"
CID=$($DOCKER run -d --rm --name ut-relay-test -p "127.0.0.1:${TEST_PORT}:8787" "$IMAGE")
cleanup() { $DOCKER rm -f ut-relay-test >/dev/null 2>&1 || true; }
trap cleanup EXIT INT TERM
i=0
while [ $i -lt 30 ]; do
    if curl -fsS "http://127.0.0.1:${TEST_PORT}/health" >/dev/null 2>&1; then break; fi
    i=$((i+1)); sleep 1
done
curl -fsS "http://127.0.0.1:${TEST_PORT}/health" && echo "  ← /health OK" || die "sağlık uç noktası yanıt vermedi (log: $DOCKER logs ut-relay-test)"
cleanup
trap - EXIT INT TERM

say "6/6 Bitti — TrueNAS 'Custom App' için YAML"
LANIP=$(hostname -I 2>/dev/null | awk '{print $1}')
cat <<YAML
services:
  relay:
    image: ${IMAGE}
    container_name: uzak-tuner-relay
    restart: unless-stopped
    environment:
      UT_RELAY_ADDR: "0.0.0.0:8787"
      UT_RELAY_HEALTH_ADDR: "127.0.0.1:8787"
    ports:
      - "${LANIP:-192.168.1.10}:8787:8787"
    healthcheck:
      test: ["CMD", "/usr/local/bin/ut-relay", "--healthcheck"]
      interval: 30s
      timeout: 5s
      start_period: 5s
      retries: 3
    security_opt:
      - no-new-privileges:true
    read_only: true
    tmpfs:
      - /tmp
YAML
cat <<'NOT'
Notlar:
- `ports` satırındaki IP, nginx-proxy-manager'ın erişebileceği LAN IP olmalı (127.0.0.1 DEĞİL,
  NPM ayrı konteynerdir). Yayınlamak istemiyorsan NPM'i aynı docker ağına alıp
  `proxy_pass http://uzak-tuner-relay:8787;` kullanabilirsin.
- Güncelleme: `git pull && sh deploy/relay/build-on-nas.sh` (TAG artır) → YAML'da etiketi değiştir → Update.
NOT
