#!/usr/bin/env python3
"""Exercise the report bridge with real cargo-audit output; never compile the target fixture."""
import json, shutil, subprocess, sys, tempfile
from pathlib import Path
root=Path(__file__).resolve().parent.parent
binary=Path(sys.argv[1] if len(sys.argv)>1 else root/'target/debug/laravel-brain').resolve()
report=subprocess.run(['cargo','audit','--json','--no-fetch','--no-yanked'],cwd=root,text=True,capture_output=True)
if report.returncode not in (0,1): raise RuntimeError(report.stderr)
value=json.loads(report.stdout)
assert isinstance(value.get('vulnerabilities',{}).get('list'),list),report.stderr
with tempfile.TemporaryDirectory(prefix='brain-security-report-') as directory:
    fixture=Path(directory)/'fixture'
    shutil.copytree(root/'fixtures/lifecycle',fixture,ignore=shutil.ignore_patterns('target','.brain'))
    (fixture/'Cargo.toml.in').rename(fixture/'Cargo.toml')
    (fixture/'audit.json').write_text(report.stdout)
    manifest=fixture/'Cargo.toml'
    manifest.write_text(manifest.read_text()+"\n[package.metadata.laravel-brain]\nsecurity-reports=['audit.json']\n")
    snapshot=Path(directory)/'scan.json'
    subprocess.run([str(binary),'scan','--project',str(fixture),'--store',str(snapshot)],check=True)
    scan=json.loads(snapshot.read_text())
    assert any(d['code']=='external_security_report' for d in scan['diagnostics'])
    count=len(value['vulnerabilities']['list'])
    print(f'Real cargo-audit JSON imported successfully ({count} vulnerabilities in this report; advisory database not refreshed by this test)')
