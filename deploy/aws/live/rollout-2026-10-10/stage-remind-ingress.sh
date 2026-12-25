set -eu
umask 077
cp -p /etc/remind/Caddyfile /etc/remind/Caddyfile.before-accounts-api
python3 - <<'PY'
from pathlib import Path
p=Path('/etc/remind/Caddyfile');s=p.read_text()
if 'api.remind.teamofsilicons.com' in s:raise SystemExit('Accounts API block exists; inspect before modifying')
s+='\napi.remind.teamofsilicons.com {\n  respond "Accounts release is being prepared" 503\n}\n'
with p.open('r+') as f:f.write(s);f.truncate()
PY
if ! docker exec remind-caddy caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile; then
  cat /etc/remind/Caddyfile.before-accounts-api > /etc/remind/Caddyfile
  exit 1
fi
docker exec remind-caddy caddy reload --config /etc/caddy/Caddyfile --adapter caddyfile
echo 'New API TLS route staged with 503; legacy and website routes unchanged.'
