#!/usr/bin/env python3
"""Check named test provenance; optionally run the complete pinned PHP reference suite.

The PHP count describes the reference implementation, never Rust coverage.
Normal cargo test runs the Rust translations without PHP or upstream installed.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import xml.etree.ElementTree as ET

root = Path(__file__).resolve().parent.parent
parser = argparse.ArgumentParser()
parser.add_argument('--upstream', type=Path)
parser.add_argument('--php', default='php')
parser.add_argument('--sync-map', action='store_true', help='Record explicit Upstream annotations from Rust tests')
parser.add_argument('--require-complete', action='store_true', help='Fail unless every original case has verified coverage or a documented exclusion')
args = parser.parse_args()
mapping = json.loads((root / 'docs/upstream-behavior-map.json').read_text())
inventory = json.loads((root / 'docs/acceptance.json').read_text())
assert mapping['baseline'] == inventory['baseline']
annotated=[]
for path in sorted((root/'tests').glob('upstream_*.rs')):
    for match in re.finditer(r'((?:// (?:Upstream|Port):[^\n]*\n)+)((?:#\[[^\n]*\]\s*)+)(?:async )?fn (\w+)',path.read_text()):
        notes,attributes,name=match.groups()
        if not re.search(r"#\[(?:tokio::)?test\]",attributes): continue
        adaptation=' '.join(line.removeprefix('// Port: ') for line in notes.splitlines() if line.startswith('// Port: '))
        for line in notes.splitlines():
            if line.startswith('// Upstream: '):
                file,case=line.removeprefix('// Upstream: ').split(' | ',1)
                row=dict(upstream_file='tests/Unit/'+file,upstream_case=case,rust_test=path.stem+'::'+name)
                if adaptation: row['adaptation']=adaptation
                annotated.append(row)
if args.sync_map:
    targets={r['rust_test'] for r in annotated}
    source_cases={(r['upstream_file'],r['upstream_case']) for r in annotated}
    mapping['cases']=[r for r in mapping['cases'] if r['rust_test'] not in targets and (r['upstream_file'],r['upstream_case']) not in source_cases]+annotated
    (root/'docs/upstream-behavior-map.json').write_text(json.dumps(mapping,indent=2)+'\n')
assert all(row in mapping['cases'] for row in annotated), 'Run --sync-map after adding explicit upstream annotations'
assert len({(c['upstream_file'],c['upstream_case']) for c in mapping['cases']}) == len(mapping['cases']), 'Duplicate upstream case counted twice'
for case in mapping['cases']:
    target, name = case['rust_test'].split('::')
    assert re.search(r'fn\s+' + re.escape(name) + r'\s*\(', (root / 'tests' / (target + '.rs')).read_text()), case
print(f"Provenance: {len(mapping['cases'])} named upstream cases mapped to Rust assertions")
case_path = root / 'docs/upstream-case-inventory.json'
case_inventory = json.loads(case_path.read_text())
assert case_inventory['baseline'] == mapping['baseline']
mapped = {(c['upstream_file'], c['upstream_case']) for c in mapping['cases']}
keys = {(c['file'], c['case']) for c in case_inventory['cases']}
assert len(keys) == len(case_inventory['cases']), 'Duplicate inventory declaration'
assert mapped <= keys, 'Mapped case absent from complete reference inventory'
assert sum(len(c['runs']) for c in case_inventory['cases']) == case_inventory['reference_runs'] == 941
for case in case_inventory['cases']:
    key = (case['file'], case['case'])
    if args.sync_map and key in mapped:
        assert case['status'] != 'not-applicable', 'Covered case incorrectly excluded'
        case['status'] = 'covered'
    if case['status'] == 'covered':
        assert key in mapped, f'Missing executable mapping: {key}'
    elif case['status'] == 'not-applicable':
        assert case.get('reason') and case.get('evidence'), f'Unsupported exclusion: {key}'
        assert key not in mapped
    else:
        assert case['status'] == 'pending', f'Unknown disposition: {key}'
if args.sync_map:
    case_path.write_text(json.dumps(case_inventory, indent=2) + '\n')
pending = [c for c in case_inventory['cases'] if c['status'] == 'pending']
print(f"Complete inventory: {len(case_inventory['cases'])} declarations / 941 reference executions; {len(pending)} pending")
if args.require_complete:
    assert not pending, 'Original behavior coverage is not complete'
if args.upstream:
    upstream = args.upstream.resolve()
    revision = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=upstream, text=True).strip()
    assert revision == mapping['baseline'], 'Review upstream revision before replacing the oracle'
    actual_suites={str(p.relative_to(upstream)) for p in (upstream/'tests/Unit').glob('*Test.php')}
    assert actual_suites == set(inventory['upstream_unit_suites']), 'Reference suite list is incomplete'
    for file, digest in inventory['upstream_unit_suites'].items():
        assert hashlib.sha256((upstream / file).read_bytes()).hexdigest() == digest, file
    for case in mapping['cases']:
        pairs = re.findall(r'''^\s*(?:it|test)\((?:'((?:\\.|[^'])*)'|"((?:\\.|[^"])*)")''', (upstream / case['upstream_file']).read_text(), re.M)
        names = [a or b for a, b in pairs]
        assert case['upstream_case'] in [n.replace("\\'", "'") for n in names], case
    artifacts = root / 'artifacts'
    artifacts.mkdir(exist_ok=True)
    junit = artifacts / 'upstream-reference.junit.xml'
    log = artifacts / 'upstream-reference.log'
    with log.open('w') as output:
        subprocess.run([args.php, 'vendor/bin/pest', '--compact', '--log-junit', str(junit)], cwd=upstream, stdout=output, stderr=subprocess.STDOUT, check=True)
    from upstream_case_inventory import enumerate_cases
    actual = enumerate_cases(upstream, junit)
    recorded = {(c['file'], c['case']): sorted(c['runs']) for c in case_inventory['cases']}
    assert actual == recorded, 'Case inventory differs from source declarations/reference dataset executions'
    cases = ET.parse(junit).findall('.//testcase')
    assert cases and not ET.parse(junit).findall('.//failure') and not ET.parse(junit).findall('.//error')
    summary = dict(baseline=revision, reference_tests=len(cases), reference_assertions=sum(int(c.get('assertions', '0')) for c in cases), mapped_upstream_cases=len(mapping['cases']), scope='PHP reference tests; counts do not describe Rust coverage')
    (artifacts / 'upstream-reference.json').write_text(json.dumps(summary, indent=2) + '\n')
    print(json.dumps(summary))
    targets=sorted({case['rust_test'].split('::')[0] for case in mapping['cases']})
    command=['cargo','test','--all-features','--locked']+[arg for target in targets for arg in ['--test',target]]
    passed=set()
    target=None
    with (artifacts/'upstream-rust-translations.log').open('w') as output:
        process=subprocess.Popen(command,cwd=root,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True)
        for line in process.stdout:
            output.write(line)
            run=re.search(r'Running tests/(\w+)\.rs',line)
            if run: target=run[1]
            test=re.match(r'test (\S+) \.\.\. ok$',line.strip())
            if target and test: passed.add(target+'::'+test[1])
        assert process.wait()==0, 'Rust translations failed; see artifacts/upstream-rust-translations.log'
    expected={case['rust_test'] for case in mapping['cases']}
    assert expected <= passed, f'Mapped Rust assertions did not execute/pass: {sorted(expected-passed)}'
    print(f'Executed and passed {len(expected)} distinct mapped Rust tests ({len(mapping["cases"])} upstream cases)')
