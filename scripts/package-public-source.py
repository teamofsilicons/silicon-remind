#!/usr/bin/env python3
"""Bundle only the Apache-2.0 public packages for the documentation site.

Needs no Rust toolchain, so the docs also build where there is none (Vercel): the bundle's Cargo.lock is this
repository's, cut down to the packages the two crates use, at the versions they were tested with. Cargo tidies the rest
of the file on first use, so build the bundle without `--locked`.
"""
from pathlib import Path
import hashlib, re, shutil, tarfile, tempfile

root = Path(__file__).resolve().parents[1]
output = root / 'docs-site/dist'
PUBLIC = ['silicon-remind-client', 'silicon-remind-cli']


def public_lock(lock: str) -> str:
    """The entries of `lock` that PUBLIC packages reach through their dependencies."""
    head, *blocks = re.split(r'(?m)^\[\[package\]\]\n', lock)
    entries = []
    for block in blocks:
        name, version = (re.search(rf'(?m)^{key} = "([^"]+)"', block).group(1) for key in ('name', 'version'))
        listed = re.search(r'(?ms)^dependencies = \[\n(.*?)^\]', block)
        # "name", or "name version" when the lock holds several versions of it.
        wanted = [tuple(item.split()[:2]) for item in re.findall(r'"([^"]+)"', listed.group(1))] if listed else []
        entries.append((name, version, wanted, block))
    reached, queue = set(), [(name,) for name in PUBLIC]
    while queue:
        want = queue.pop()
        found = [entry for entry in entries if (entry[0],) == want or entry[:2] == want]
        if len(found) != 1:
            raise SystemExit(f'Cargo.lock has {len(found)} packages for {" ".join(want)}')
        if found[0][:2] not in reached:
            reached.add(found[0][:2])
            queue += found[0][2]
    return head + ''.join(f'[[package]]\n{block.rstrip()}\n\n' for name, version, _, block in entries
                          if (name, version) in reached).rstrip() + '\n'


def main() -> None:
    with tempfile.TemporaryDirectory(prefix='remind-public-source-') as work:
        stage = Path(work) / 'remind-client-source'
        stage.mkdir()
        (stage / 'Cargo.toml').write_text('[workspace]\nmembers = ["crates/client", "crates/cli"]\nresolver = "3"\n')
        (stage / 'Cargo.lock').write_text(public_lock((root / 'Cargo.lock').read_text()))
        for package in ['client', 'cli']:
            destination = stage / 'crates' / package
            destination.mkdir(parents=True)
            for name in ['src', 'docs', 'Cargo.toml', 'README.md', 'LICENSE', 'openapi.yaml']:
                source = root / 'crates' / package / name
                if source.is_dir(): shutil.copytree(source, destination / name)
                else: shutil.copyfile(source, destination / name)
        archive = output / 'remind-client-source.tar.gz'
        with tarfile.open(archive, 'w:gz') as tar:
            tar.add(stage, arcname=stage.name)
        (output / 'remind-client-source.sha256').write_text(hashlib.sha256(archive.read_bytes()).hexdigest() + '  remind-client-source.tar.gz\n')
    print('Packaged public CLI/client source; backend source and credentials excluded')


if __name__ == '__main__':
    main()
