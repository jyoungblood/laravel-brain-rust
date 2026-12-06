#!/usr/bin/env python3
"""Compare a narrow, explicit semantic contract, not language-dependent node IDs or complexity."""
import json, re, sys
from pathlib import Path

def project(graph):
    def identity(n):
        kind, data = n['type'], n['data']
        symbol = re.split(r'::|\\', data.get('fqcn', ''))[-1]
        if kind == 'model': return f'model:{symbol}'
        if kind == 'event': return f'event:{symbol}'
        if kind == 'listener': return 'listener:receipt' # PHP ReceiptListener::handle ↔ Rust receipt(Event<OrderPlaced>)
        if kind in ('action', 'service') and data.get('method'): return f'{kind}:{data["method"]}'
        return None
    nodes = {n['id']: identity(n) for n in graph['nodes']}
    service = next(n for n in graph['nodes'] if n['type'] == 'service' and n['data'].get('method') == 'load')
    interesting = {('action:index', 'service:load'), ('service:load', 'model:User'), ('action:store', 'event:OrderPlaced'), ('event:OrderPlaced', 'listener:receipt')}
    edges = sorted({(nodes[e['source']], nodes[e['target']]) for e in graph['edges'] if (nodes[e['source']], nodes[e['target']]) in interesting})
    return {
        'routes': sorted([n['data']['method'], n['data']['uri']] for n in graph['nodes'] if n['type'] == 'route' and n['data']['uri'] == '/api/orders'),
        'lifecycle': [list(e) for e in edges],
        'relationships': sorted({(nodes[e['source']], e['label'], nodes[e['target']]) for e in graph['edges'] if e['type'] == 'model-relationship' and nodes[e['source']] in ('model:User','model:Post')}),
        'cache': service['data']['cacheOps'],
        'loopQueryWarning': service['data'].get('hasN1', False),
    }

root = Path(__file__).resolve().parent.parent
if len(sys.argv) == 3 and sys.argv[1] == '--record-upstream':
    output = project(json.loads(Path(sys.argv[2]).read_text()))
    (root/'fixtures/expected/upstream-lifecycle.json').write_text(json.dumps(output, indent=2)+'\n')
    print('Recorded pinned PHP oracle contract')
else:
    path = Path(sys.argv[1]) if len(sys.argv)>1 else root/'artifacts/lifecycle.json'
    value = json.loads(path.read_text())
    actual = json.loads(json.dumps(project(value.get('graph', value))))
    expected = json.loads((root/'fixtures/expected/upstream-lifecycle.json').read_text())
    if actual != expected:
        import difflib
        print('\n'.join(difflib.unified_diff(json.dumps(expected,indent=2).splitlines(),json.dumps(actual,indent=2).splitlines(),fromfile='PHP reference',tofile='Rust port')))
        raise SystemExit(1)
    print('PHP ↔ Rust contract passed: routes, four lifecycle links, two model relationships, cache operation, loop-query warning')
