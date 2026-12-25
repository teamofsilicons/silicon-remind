#!/usr/bin/env python3
"""Run on the standalone host AFTER migrations; stage, health-check and swap only API/worker."""
import json, os, re, subprocess, sys, time
from pathlib import Path
image=sys.argv[1]
if not re.fullmatch(r'234951665042\.dkr\.ecr\.us-east-1\.amazonaws\.com/silicon-remind-production@sha256:[a-f0-9]{64}',image):raise SystemExit('Use a digest-pinned Remind image')
def run(*args,**kwargs):return subprocess.run(args,check=True,text=True,**kwargs)
def output(*args):return subprocess.check_output(args,text=True)
secret=json.loads(output('aws','secretsmanager','get-secret-value','--region','us-east-1','--secret-id','silicon-remind/runtime-production','--query','SecretString','--output','text'))
envfile=Path('/etc/remind/runtime.env'); previous=envfile.read_text()
values=dict(line.split('=',1) for line in previous.splitlines() if '=' in line)
for key in ('REMIND_POSTMARK_SERVER_TOKEN','REMIND_TELEMETRY_TABLE_KEY','REMIND_TELEMETRY_ENABLED','REMIND_TELEMETRY_HOME'):
 if key in secret:
  value=secret[key]
  if not isinstance(value,str) or any(c in value for c in '\r\n\0'):raise SystemExit('Invalid runtime configuration field: '+key)
  values[key]=value
backup=Path('/etc/remind/runtime.before-20260913.env')
if not backup.exists():backup.write_text(previous);os.chmod(backup,0o600)
envfile.write_text(''.join(k+'='+v+'\n' for k,v in sorted(values.items())));os.chmod(envfile,0o600)
password=output('aws','ecr','get-login-password','--region','us-east-1')
run('docker','login','--username','AWS','--password-stdin','234951665042.dkr.ecr.us-east-1.amazonaws.com',input=password,stdout=subprocess.DEVNULL)
run('docker','pull',image)
old={name:output('docker','inspect',name,'--format','{{.Config.Image}}').strip() for name in ('remind-api','remind-worker')}
for kind in ('api','worker'):
 p=Path('/var/lib/remind/telemetry-'+kind);p.mkdir(parents=True,exist_ok=True);os.chmod(p,0o700);os.chown(p,10001,10001)
def start(name,kind,ref,temporary=False):
 args=['docker','run','-d','--name',name,'--restart','unless-stopped','--network','remind','--env-file',str(envfile),'--read-only','--tmpfs','/tmp:rw,noexec,nosuid,size=64m','--cap-drop','ALL','--security-opt','no-new-privileges:true','--log-opt','max-size=10m','--log-opt','max-file=3']
 if not temporary: args+=['--mount','type=bind,source=/var/lib/remind/telemetry-'+kind+',target=/var/lib/remind/telemetry']
 else:args+=['-e','REMIND_TELEMETRY_HOME=/tmp/remind-telemetry']
 port='8080' if kind=='api' else '9090'
 args+=['--health-cmd',f'busybox wget -q -O /dev/null http://127.0.0.1:{port}/health/ready','--health-interval','30s','--health-timeout','5s','--health-retries','3','--entrypoint','/usr/local/bin/remind-'+kind,ref]
 run(*args,stdout=subprocess.DEVNULL)
def ready(name,kind):
 port='8080' if kind=='api' else '9090'
 for _ in range(30):
  if subprocess.run(['docker','exec',name,'busybox','wget','-q','-O','/dev/null','http://127.0.0.1:'+port+'/health/ready'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL).returncode==0:return
  time.sleep(2)
 raise RuntimeError(name+' did not become ready')
try:
 start('remind-release-preflight','api',image,True);ready('remind-release-preflight','api')
 run('docker','exec','remind-release-preflight','busybox','wget','-q','-O','/dev/null','http://127.0.0.1:8080/api/versions')
 time.sleep(8)
 if output('docker','inspect','remind-release-preflight','--format','{{.RestartCount}}').strip() != '0':raise RuntimeError('Preflight restarted during telemetry delivery')
 ready('remind-release-preflight','api')
except Exception:
 envfile.write_text(previous)
 raise
finally:
 subprocess.run(['docker','rm','-f','remind-release-preflight'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
changed=[]
try:
 for name,kind in [('remind-api','api'),('remind-worker','worker')]:
  run('docker','stop','-t','30',name,stdout=subprocess.DEVNULL)
  run('docker','rm',name,stdout=subprocess.DEVNULL);changed.append((name,kind))
  start(name,kind,image);ready(name,kind)
except Exception:
 envfile.write_text(previous)
 for name,kind in changed:
  subprocess.run(['docker','rm','-f',name],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
  start(name,kind,old[name]);ready(name,kind)
 raise
startup=Path('/usr/local/sbin/remind-start');before=startup.read_text()
backup=Path('/usr/local/sbin/remind-start.before-20260913')
if not backup.exists():backup.write_text(before)
s=before
for oldimage in set(old.values()):s=s.replace(oldimage,image)
for kind in ('api','worker'):
 needle='  --entrypoint /usr/local/bin/remind-'+kind
 if 'source=/var/lib/remind/telemetry-'+kind not in s:s=s.replace(needle,'  --mount type=bind,source=/var/lib/remind/telemetry-'+kind+',target=/var/lib/remind/telemetry \\\n'+needle)
startup.write_text(s)
print(json.dumps({'image':image,'previous':old,'api':'ready','worker':'ready','caddy':'preserved','frontend':'preserved'}))
