"""Enumerate every pinned PHP declaration and associate every JUnit dataset execution."""
import re
import xml.etree.ElementTree as ET

def enumerate_cases(upstream, junit):
    cases = []
    for path in sorted((upstream / 'tests/Unit').glob('*Test.php')):
        source = path.read_text()
        for match in re.finditer(r'''^\s*(?:it|test)\((?:'((?:\\.|[^'])*)'|"((?:\\.|[^"])*)")''', source, re.M):
            title = (match[1] or match[2]).replace("\\'", "'")
            cases.append(dict(file=str(path.relative_to(upstream)), case=title, runs=[]))
    seen_runs = set()
    for test in ET.parse(junit).findall('.//testcase'):
        file = test.attrib['file'].split('::')[0]
        title = test.attrib['name']
        identity = (file, title)
        assert identity not in seen_runs, f'Duplicate reference execution: {identity}'
        seen_runs.add(identity)
        if file == 'tests/ArchTest.php':
            cases.append(dict(file=file, case=title, runs=[title]))
            continue
        matches = [c for c in cases if c['file'] == file and c['case'].replace('\\\\', '\\') in title.replace('{@*}', '*/')]
        assert matches, f'Reference execution has no source declaration: {identity}'
        longest = max(len(c['case']) for c in matches)
        matches = [c for c in matches if len(c['case']) == longest]
        assert len(matches) == 1, f'Ambiguous reference declaration: {identity}'
        matches[0]['runs'].append(title)
    assert all(c['runs'] for c in cases), [c for c in cases if not c['runs']]
    return {(c['file'], c['case']): sorted(c['runs']) for c in cases}
