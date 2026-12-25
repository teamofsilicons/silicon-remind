import base64,hashlib,ipaddress,json,pathlib,subprocess,urllib.parse
base=pathlib.Path(__file__).resolve().parent
source=(base/'remind-docs-candidate/SOURCE_REVISION').read_text().strip()
digest=hashlib.sha256((base/'remind-docs-candidate/remind-docs.tar.gz').read_bytes()).hexdigest()
token=subprocess.check_output(['gh','auth','token'],text=True).strip()
ip=next(x for x in reversed(subprocess.check_output(['dig','@1.1.1.1','api.github.com','A','+short'],text=True).splitlines()) if x and all(c.isdigit() or c=='.' for c in x))
header=base/'remind-docs-headers-private'
cfg='url = '+json.dumps('https://api.github.com/repos/teamofsilicons/silicon-remind/actions/artifacts/11672576962/zip')+'\nheader = '+json.dumps('Authorization: Bearer '+token)+'\n'
subprocess.run(['curl','--fail','--silent','--show-error','--resolve','api.github.com:443:'+ip,'-D',str(header),'-o','/dev/null','--config','-'],input=cfg,text=True,check=True)
url=next(l.split(':',1)[1].strip() for l in header.read_text().splitlines() if l.lower().startswith('location:'));header.unlink()
encoded=base64.b64encode(('url = '+json.dumps(url)+'\n').encode()).decode()
s=f'''set -eu
umask 077
stage=/var/tmp/remind-docs-{source}
install -d -m 0700 "$stage"
printf '%s' '{encoded}' | base64 -d > "$stage/download.conf"
curl --fail --silent --show-error --config "$stage/download.conf" -o "$stage/artifact.zip"
rm "$stage/download.conf"
python3 - "$stage" <<'EXTRACT'
import pathlib,sys,zipfile
p=pathlib.Path(sys.argv[1])
with zipfile.ZipFile(p/'artifact.zip') as z:z.extractall(p)
assert (p/'SOURCE_REVISION').read_text().strip()=='{source}'
EXTRACT
cd "$stage"
printf '%s  %s\\n' '{digest}' 'remind-docs.tar.gz' | sha256sum -c -
release=/var/lib/remind-docs/releases/{source}
install -d -m 0755 "$release"
tar -xzf remind-docs.tar.gz -C "$release"
find "$release" -type d -exec chmod 755 {{}} +
find "$release" -type f -exec chmod 644 {{}} +
test -f "$release/index.html"
readlink /var/lib/remind-docs/current > /var/lib/remind-docs/current.before-accounts-{source[:7]}
ln -s releases/{source} /var/lib/remind-docs/current.new
mv -Tf /var/lib/remind-docs/current.new /var/lib/remind-docs/current
curl --fail --silent --show-error https://docs.remind.teamofsilicons.com/ -o "$stage/public-index.html"
python3 - "$stage" <<'VERIFY'
from pathlib import Path
import sys
assert 'Remind' in (Path(sys.argv[1])/'public-index.html').read_text()
print('Remind documentation HTTP200; verified source {source} and archive {digest}; prior symlink retained.')
VERIFY
'''
p=base/'remind-docs-install-private.sh';p.write_text(s);p.chmod(0o600)
subprocess.run(['python3',str(base/'ssm.py'),'i-0546693fac4a32d6d',str(p),str(base/'remind-docs-install-result.json')],check=True)
