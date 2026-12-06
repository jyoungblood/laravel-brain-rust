#!/usr/bin/env python3
"""Compare saved, independently collected Workhole graphs; never boot either app."""
from pathlib import Path
import argparse, json
parser=argparse.ArgumentParser()
parser.add_argument('php_graph_directory', type=Path)
parser.add_argument('rust_snapshot', type=Path)
args=parser.parse_args()
php_path=args.php_graph_directory if args.php_graph_directory.is_file() else args.php_graph_directory/'.graph-erd--models.json'
php=json.loads(php_path.read_text())
rust=json.loads(args.rust_snapshot.read_text())
erd=rust['tabs']['erd--models']
def relationships(graph):
    names={n['id']:n['label'] for n in graph['nodes']}
    return {(names[e['source']],e['label'],names[e['target']]) for e in graph['edges']}
expected=relationships(php); actual=relationships(erd)
assert expected==actual, f'ERD differs: PHP only {sorted(expected-actual)}; Rust only {sorted(actual-expected)}'
assert not any(n['data'].get('regions') for n in erd['nodes']), 'ERD contains invocation-specific transaction regions'
php_models={n['label'] for n in php['nodes']}; rust_models={n['label'] for n in erd['nodes']}
route=next(t for t in rust['manifest']['tabs'] if t['label']=='GET /admin/users')
graph=rust['tabs'][route['id']]
assert not any(n['data'].get('regions') for n in graph['nodes']), 'Read-only admin index inherited an unrelated transaction'
assert not any('TicketPolicy' in n['id'] or 'FileAttachmentPolicy' in n['id'] for n in graph['nodes']), 'Admin index reaches unrelated resource policies'
report={'matchedRelationships':len(expected),'sharedModels':sorted(php_models & rust_models),'rustOnlyModels':sorted(rust_models-php_models),'phpOnlyModels':sorted(php_models-rust_models),'adminRouteNodes':len(graph['nodes']),'adminRouteEdges':len(graph['edges']),'readRouteTransactions':0}
root=Path(__file__).resolve().parent.parent
(root/'artifacts/php-erd.json').write_text(json.dumps(php,indent=2)+'\n')
(root/'artifacts/workhole-parity-report.json').write_text(json.dumps(report,indent=2)+'\n')
print(f"Shared ERD: {len(expected)} matching relationships, {len(php_models & rust_models)} shared models")
print('Rust-only models:', ', '.join(report['rustOnlyModels']))
print(f"GET /admin/users: {len(graph['nodes'])} nodes, no unrelated policies or transaction regions")
