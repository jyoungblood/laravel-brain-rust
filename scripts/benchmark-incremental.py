#!/usr/bin/env python3
"""Compare cached scans to cold scans on a disposable COPY of Workhole sources."""
import argparse
import json
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser()
parser.add_argument('binary', type=Path)
parser.add_argument('project', type=Path)
parser.add_argument('--output', type=Path, default=Path('artifacts/incremental-benchmark.json'))
parser.add_argument('--build-label', default='debug')
args = parser.parse_args()
binary = args.binary.resolve()

def comparable(scan):
    return dict(nodes=scan['graph']['nodes'], edges=scan['graph']['edges'], diagnostics=scan['diagnostics'], sources=scan['sources'], tabs={k: dict(nodes=v['nodes'], edges=v['edges']) for k, v in scan['tabs'].items()})

with tempfile.TemporaryDirectory(prefix='brain-incremental-') as temporary:
    root = Path(temporary)
    for directory in ['src', 'resources', 'routes', 'config', 'database']:
        source = args.project / directory
        if source.is_dir():
            shutil.copytree(source, root / directory, ignore=shutil.ignore_patterns('node_modules', 'target', '.git', '.env', '.DS_Store'))
    for name in ['Cargo.toml', 'Cargo.lock', 'package.json', 'package-lock.json']:
        if (args.project / name).is_file():
            shutil.copyfile(args.project / name, root / name)
    store = root / '.brain/snapshot.json'
    def run(full=False):
        start = time.perf_counter()
        subprocess.run([str(binary), 'scan', '--project', str(root), '--store', str(store)] + (['--full'] if full else []), check=True, capture_output=True)
        seconds = time.perf_counter() - start
        return seconds, json.loads(store.read_text())
    cold, unchanged, changed = [], [], []
    edit = root / 'src/http/handlers/timelines.rs'
    original = edit.read_text()
    anchor = '    let user_id = &user.id;'
    assert anchor in original, 'Update the disposable edit for this source revision'
    for i in range(3):
        seconds, base = run(full=True)
        cold.append(seconds)
        seconds, reused = run()
        unchanged.append(seconds)
        assert reused['manifest']['analysis']['mode'] == 'unchanged'
        assert comparable(base) == comparable(reused)
        edit.write_text(original.replace(anchor, f'    let _brain_incremental_check = {i};\n{anchor}', 1))
        seconds, incremental = run()
        changed.append(seconds)
        _, reference = run(full=True)
        if comparable(incremental) != comparable(reference):
            args.output.parent.mkdir(exist_ok=True, parents=True)
            (args.output.parent / 'brain-incremental-actual.json').write_text(json.dumps(incremental))
            (args.output.parent / 'brain-incremental-expected.json').write_text(json.dumps(reference))
            raise AssertionError(f"Cached scan differs from full rebuild: {incremental['manifest']['analysis']}; diagnostic snapshots saved in {args.output.parent}")
        assert incremental['manifest']['analysis']['mode'] == 'incremental'
    report = dict(binary=str(binary), corpus=str(args.project.resolve()), copies_only=True, build=args.build_label, runs=3, cold_seconds=cold, unchanged_seconds=unchanged, body_edit_seconds=changed, median_seconds=dict(cold=statistics.median(cold), unchanged=statistics.median(unchanged), body_edit=statistics.median(changed)), analysis=incremental['manifest']['analysis'], differential='graph nodes/edges, tabs, diagnostics and source snapshots identical to clean rebuilds')
    args.output.parent.mkdir(exist_ok=True, parents=True)
    args.output.write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps(report, indent=2))
