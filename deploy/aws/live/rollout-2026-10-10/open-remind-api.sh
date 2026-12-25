set -eu
umask 077
cp -p /etc/remind/Caddyfile /etc/remind/Caddyfile.before-accounts-open
python3 - <<'PY'
from pathlib import Path
p=Path('/etc/remind/Caddyfile');s=p.read_text()
old='api.remind.teamofsilicons.com {\n  respond "Accounts release is being prepared" 503\n}'
new='''api.remind.teamofsilicons.com {
  encode gzip
  @public path /api/* /health/* /webhook /webhook/
  handle @public {
    reverse_proxy remind-accounts-api:8080
  }
  handle {
    respond "Not found" 404
  }
}'''
if s.count(old)!=1:raise SystemExit('Expected exactly one staged API gate')
with p.open('r+') as f:f.write(s.replace(old,new));f.truncate()
PY
if ! docker exec remind-caddy caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile; then
 cat /etc/remind/Caddyfile.before-accounts-open > /etc/remind/Caddyfile
 exit 1
fi
docker exec remind-caddy caddy reload --config /etc/caddy/Caddyfile --adapter caddyfile
docker exec remind-accounts-api busybox wget -q -O - http://127.0.0.1:8080/health/ready
docker exec remind-accounts-worker busybox wget -q -O - http://127.0.0.1:9090/health/ready
