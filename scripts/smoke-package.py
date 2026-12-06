#!/usr/bin/env python3
"""Exercise an installed executable, independent of the checkout's build directory."""
from pathlib import Path
import json, subprocess, sys, tempfile
binary = str(Path(sys.argv[1]).resolve())
root = Path(__file__).resolve().parent.parent
with tempfile.TemporaryDirectory(prefix='laravel-brain-installed-') as temporary:
    fixtures = Path(temporary) / 'fixtures'
    subprocess.run([str(root / 'scripts/prepare-fixtures.sh'), str(fixtures)], check=True)
    project = fixtures / 'lifecycle'
    snapshot = str(Path(temporary) / 'snapshot.json')
    options = ['--project', str(project), '--store', snapshot]
    subprocess.run([binary, 'scan', *options], cwd=temporary, check=True)
    data = json.loads(Path(snapshot).read_text())
    assert data['manifest']['totalRoutes'] == 6
    assert not (project / 'target').exists()
    context = subprocess.check_output([binary, 'export-context', *options, '--route', '/api/orders', '--format', 'json'], cwd=temporary, text=True)
    assert 'orders' in context
    requests = [
        {'jsonrpc':'2.0','id':1,'method':'initialize','params':{'protocolVersion':'2024-11-05','capabilities':{},'clientInfo':{'name':'package-smoke','version':'1'}}},
        {'jsonrpc':'2.0','id':2,'method':'tools/list'},
        {'jsonrpc':'2.0','id':3,'method':'tools/call','params':{'name':'brain_get_manifest','arguments':{}}},
    ]
    result = subprocess.run([binary,'mcp',*options],cwd=temporary,input=''.join(json.dumps(r)+'\n' for r in requests),text=True,capture_output=True,check=True)
    replies = [json.loads(line) for line in result.stdout.splitlines()]
    assert [r['id'] for r in replies] == [1,2,3]
    assert all('error' not in r for r in replies)
    assert len(replies[1]['result']['tools']) == 10
    assert 'totalRoutes' in json.dumps(replies[2]['result'])
    print('Installed package: source scan, context export and MCP stdio handshake/tool call passed')
