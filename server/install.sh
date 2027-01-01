#!/usr/bin/env bash
# Installe ou met à jour Vol Scanner sur le VPS (Debian ou Ubuntu). À lancer en root depuis ce dossier :
#   cd /root/vol-scanner && bash install.sh
# Compile le serveur Rust sur place (5 à 15 minutes la première fois, une à deux ensuite), l'installe dans
# /opt/vol-scanner et le lance au démarrage du VPS. Le .env, la base et les réglages sont gardés.
set -euo pipefail

DEST=/opt/vol-scanner
UTIL=volscanner
PORT=8004
cd "$(dirname "$0")"

echo "== Outils de compilation"
apt-get update -qq
apt-get install -y -qq build-essential pkg-config curl ca-certificates >/dev/null
if [ ! -x "$HOME/.cargo/bin/cargo" ] && ! command -v cargo >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
fi
# shellcheck disable=SC1091
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"

echo "== Compilation (patience la première fois)"
MEMOIRE=$(awk '/MemTotal/ {print int($2/1024)}' /proc/meminfo)
TACHES=2
[ "$MEMOIRE" -lt 1800 ] && TACHES=1
cargo build --release -j "$TACHES"

echo "== Installation dans $DEST"
id -u "$UTIL" >/dev/null 2>&1 || useradd --system --home "$DEST" --shell /usr/sbin/nologin "$UTIL"
mkdir -p "$DEST/donnees"
systemctl stop vol-scanner 2>/dev/null || true
install -m 755 target/release/vol-scanner "$DEST/vol-scanner"

if [ ! -f "$DEST/.env" ]; then
  JETON=$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')
  cat > "$DEST/.env" <<EOF
# Vol Scanner : configuration du serveur
VS_ADRESSE=0.0.0.0:$PORT
VS_DONNEES=$DEST/donnees
JETON=$JETON
TZ=Europe/Paris
RUST_LOG=vol_scanner=info,warn

# Facultatif : on peut aussi tout régler dans l'onglet Réglages de l'application.
TRAVELPAYOUTS_JETON=
IA_URL=groq
IA_CLE=
DISCORD_WEBHOOK=
EOF
fi
chown -R "$UTIL:$UTIL" "$DEST"
chmod 600 "$DEST/.env"

install -m 644 vol-scanner.service /etc/systemd/system/vol-scanner.service
systemctl daemon-reload
systemctl enable vol-scanner >/dev/null 2>&1
systemctl restart vol-scanner

if command -v ufw >/dev/null 2>&1 && ufw status | grep -q "Status: active"; then
  ufw allow "$PORT/tcp" >/dev/null
fi

echo "== Vérifications"
sleep 3
systemctl is-active --quiet vol-scanner && echo "   service : actif" || echo "   service : en panne, voir journalctl -u vol-scanner -n 50"
CODE=$(curl -s -o /dev/null -w "%{http_code}" -X POST https://mcp.kiwi.com/ -H "Content-Type: application/json" \
  -H "Accept: application/json, text/event-stream" -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}' || true)
if [ "$CODE" = "200" ]; then
  echo "   Kiwi.com répond depuis ce VPS"
else
  echo "   ATTENTION : Kiwi.com répond $CODE depuis ce VPS."
fi

IP=$(hostname -I | awk '{print $1}')
echo
echo "Vol Scanner tourne sur  http://$IP:$PORT"
echo "Jeton (onglet Connexion) : $(grep '^JETON=' "$DEST/.env" | cut -d= -f2)"
