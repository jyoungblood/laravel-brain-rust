#!/usr/bin/env python3
from pathlib import Path
import hashlib,json
root=Path(__file__).resolve().parent.parent
baseline=json.loads((root/'docs/upstream-frontend.json').read_text())
adapted=baseline['adaptations']
assert all(path in baseline['files'] and reason.strip() for path,reason in adapted.items()), 'Every UI adaptation needs a baseline file and reason'
unchanged=0
for path,expected in baseline['files'].items():
    actual=hashlib.sha256((root/'frontend'/path).read_bytes()).hexdigest()
    if path not in adapted:
        assert actual==expected, f'Unreviewed upstream UI change: {path}'
        unchanged+=1
print(f'UI fidelity: {unchanged} upstream files identical; {len(adapted)} declared Rust adaptations')
