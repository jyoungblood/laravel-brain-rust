#!/usr/bin/env python3
"""Inventory gate, deliberately distinct from passing implementation tests."""
from pathlib import Path
import argparse, hashlib, json, subprocess, sys
root = Path(__file__).resolve().parent.parent
parser = argparse.ArgumentParser()
parser.add_argument('--upstream', type=Path)
parser.add_argument('--require-full', action='store_true')
args = parser.parse_args()
data = json.loads((root / 'docs/acceptance.json').read_text())
assert data['baseline'] == '07df09a40269db5bdac7ec242141bb825eae4e51'
assert len({row['id'] for row in data['acceptance']}) == len(data['acceptance'])
for row in data['acceptance']:
    assert row['boundary'] and row['evidence'], row['id']
    assert row['status'] in {'complete', 'verified-with-boundaries', 'excluded', 'pending'}, row['id']
    for evidence in row['evidence']:
        assert (root / evidence).is_file(), evidence
if args.upstream:
    revision = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=args.upstream, text=True).strip()
    assert revision == data['baseline'], 'Upstream revision changed: review the acceptance inventory'
    actual = {str(p.relative_to(args.upstream)): hashlib.sha256(p.read_bytes()).hexdigest()
              for p in sorted((args.upstream / 'tests/Unit').glob('*Test.php'))}
    assert actual == data['upstream_unit_suites'], 'Upstream suite inventory changed: reconcile new/changed/removed tests'
cases = json.loads((root / 'docs/upstream-case-inventory.json').read_text())
assert cases['baseline'] == data['baseline']
pending = [case for case in cases['cases'] if case['status'] == 'pending']
open_gates = [row for row in data['acceptance'] if row['status'] == 'pending']
applicable_complete = bool(cases['cases']) and not pending and not open_gates
assert data['applicable_behavior_complete'] == applicable_complete, 'Applicable coverage claim disagrees with pending cases/gates'
# Validate actual mappings and evidence; an edited summary must never waive missing tests.
command = [sys.executable, str(root / 'scripts/verify-upstream-behavior.py')]
if applicable_complete:
    command.append('--require-complete')
subprocess.run(command, check=True)
universal_complete = all(row['status'] == 'complete' for row in data['acceptance'])
assert data['full_parity'] == universal_complete, 'Universal parity claim disagrees with boundaries/exclusions'
print(f"Inventory: {len(data['upstream_unit_suites'])} upstream unit suites; {len(pending)} pending cases; {len(open_gates)} pending feature gates")
print('Applicable behavior coverage: ' + ('complete' if applicable_complete else 'incomplete'))
print('Universal parity: ' + ('established' if data['full_parity'] else 'not claimed; explicit static-analysis boundaries and language/platform exclusions remain'))
if args.require_full and not data['full_parity']:
    raise SystemExit(1)
