#!/usr/bin/env python3
"""Publish the static docs through SSM to the existing standalone Remind host."""
import argparse, base64, hashlib, io, json, subprocess, tarfile, time
from pathlib import Path
p = argparse.ArgumentParser()
p.add_argument('--profile', default='silicon-production')
p.add_argument('--region', default='us-east-1')
p.add_argument('--instance', default='i-0546693fac4a32d6d')
p.add_argument('--directory', type=Path, default=Path(__file__).resolve().parents[2] / 'docs-site/dist')
a = p.parse_args()
if not (a.directory / 'index.html').is_file(): raise SystemExit('Build the documentation first')
base = ['aws', '--profile', a.profile, '--region', a.region]
def aws(*args): return json.loads(subprocess.check_output([*base, *args, '--output', 'json']))
def remote(script, comment):
    result = aws('ssm', 'send-command', '--instance-ids', a.instance, '--document-name', 'AWS-RunShellScript', '--parameters', json.dumps({'commands':[script],'executionTimeout':['120']}), '--comment', comment)
    cid = result['Command']['CommandId']
    deadline = time.monotonic() + 150
    while time.monotonic() < deadline:
        time.sleep(2)
        result = aws('ssm', 'get-command-invocation', '--command-id', cid, '--instance-id', a.instance)
        if result['Status'] in ('Pending','InProgress','Delayed'): continue
        if result['Status'] != 'Success': raise RuntimeError(result.get('StandardErrorContent','') + result.get('StandardOutputContent',''))
        return cid, result.get('StandardOutputContent','')
    raise TimeoutError(f'SSM command {cid} did not complete')
stream=io.BytesIO()
with tarfile.open(fileobj=stream,mode='w:gz') as archive:
    for item in sorted(a.directory.rglob('*')):
        if item.is_file(): archive.add(item,arcname=item.relative_to(a.directory))
data=stream.getvalue(); digest=hashlib.sha256(data).hexdigest(); release=digest[:20]
encoded=base64.b64encode(data).decode()
for i,offset in enumerate(range(0,len(encoded),16000)):
    remote(f"umask 077; mkdir -p /tmp/remind-docs-{release}; printf '%s' '{encoded[offset:offset+16000]}' > /tmp/remind-docs-{release}/{i:05d}.part",'Upload public Remind documentation chunk')
print(f'Uploaded {len(data)} bytes of public documentation',flush=True)
script=f'''set -eu
cat /tmp/remind-docs-{release}/*.part | base64 -d > /tmp/remind-docs-{release}.tar.gz
echo '{digest}  /tmp/remind-docs-{release}.tar.gz' | sha256sum -c -
install -d -m 0755 /var/lib/remind-docs/releases/{release}
tar --no-same-owner -xzf /tmp/remind-docs-{release}.tar.gz -C /var/lib/remind-docs/releases/{release}
chmod -R a+rX /var/lib/remind-docs/releases/{release}
ln -sfn releases/{release} /var/lib/remind-docs/current.next
mv -Tf /var/lib/remind-docs/current.next /var/lib/remind-docs/current
cat > /etc/systemd/system/remind-docs.service <<'UNIT'
[Unit]
Description=Silicon Remind public documentation
Requires=docker.service
After=docker.service network-online.target
[Service]
Restart=always
RestartSec=5
ExecStartPre=-/usr/bin/docker rm -f remind-docs
ExecStart=/usr/bin/docker run --name remind-docs --network remind --mount type=bind,source=/var/lib/remind-docs,target=/srv,readonly --read-only --tmpfs /tmp:rw,noexec,nosuid,size=16m --cap-drop ALL --cap-add NET_BIND_SERVICE --security-opt no-new-privileges:true --memory 64m --log-opt max-size=5m --log-opt max-file=2 caddy:2.10.2-alpine caddy file-server --root /srv/current --listen :8080
ExecStop=/usr/bin/docker stop -t 10 remind-docs
[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable remind-docs.service
systemctl restart remind-docs.service
for attempt in $(seq 1 15); do
  if docker exec remind-caddy wget -q -O /dev/null http://remind-docs:8080/; then break; fi
  sleep 1
done
docker exec remind-caddy wget -q -O /dev/null http://remind-docs:8080/
python3 - <<'PY'
from pathlib import Path
p=Path('/etc/remind/Caddyfile')
s=p.read_text()
if 'docs.remind.teamofsilicons.com {{' not in s:
    Path('/etc/remind/Caddyfile.before-docs').write_text(s)
    p.write_text(s+'\\ndocs.remind.teamofsilicons.com {{\\n  encode gzip\\n  header X-Content-Type-Options nosniff\\n  header Referrer-Policy no-referrer\\n  reverse_proxy remind-docs:8080\\n}}\\n')
PY
if ! docker exec remind-caddy caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile; then
  test ! -f /etc/remind/Caddyfile.before-docs || cat /etc/remind/Caddyfile.before-docs > /etc/remind/Caddyfile
  exit 1
fi
docker exec remind-caddy caddy reload --config /etc/caddy/Caddyfile --adapter caddyfile
systemctl is-active remind-docs.service
rm -rf /tmp/remind-docs-{release} /tmp/remind-docs-{release}.tar.gz
'''
cid,out=remote(script,'Activate Remind documentation on the existing server')
print(json.dumps({'command_id':cid,'release':release,'sha256':digest,'url':'https://docs.remind.teamofsilicons.com','result':out}))
