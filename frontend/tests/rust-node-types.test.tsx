import { afterEach, expect, test, vi } from 'vitest'
import { cleanup, fireEvent, render } from '@testing-library/react'
import { readFileSync } from 'node:fs'
import App from '../src/App'
import type { GraphElement } from '../src/types/graph'
import { ACCENT_COLORS, ACCENT_COLORS_LIGHT, BG_COLORS, BG_COLORS_LIGHT } from '../src/utils/graphConstants'
import { graphToMermaid } from '../src/utils/exportUtils'
import { buildLayoutNode } from '../src/utils/graphLayoutD3'

// Keep real App loading/filter state; replace only the canvas surface, unavailable in jsdom.
vi.mock('../src/components/GraphView', () => ({ GraphView: ({ elements, visibleTypes }: { elements: GraphElement[], visibleTypes: Set<string> }) => (
  <div data-testid="graph-surface">{elements.filter(e => !e.data.source && visibleTypes.has(String(e.data.type))).map(e => <span key={e.data.id}>{String(e.data.label)}</span>)}</div>
) }))
const snapshot = JSON.parse(readFileSync('../artifacts/lifecycle.json', 'utf8'))
const graph = { ...snapshot.graph, nodes: [
  { id: 'dto', type: 'resource', label: 'OrderResource', data: { payloadKeys: ['id'] } },
  { id: 'error', type: 'exception', label: 'OrderFailure', data: {} },
], edges: [] }
afterEach(() => { cleanup(); vi.unstubAllGlobals(); localStorage.clear(); window.history.replaceState({}, '', '/') })

test.each(['dark', 'light'])('Rust resource/exception cards are visible, filterable and restorable in %s mode', async theme => {
  localStorage.setItem('lb-theme', theme)
  window.history.replaceState({}, '', '/?tab=rust-types')
  vi.stubGlobal('fetch', vi.fn(async (url: string) => ({ ok: true, json: async () => url.includes('.graph-manifest.json')
    ? { ...snapshot.manifest, tabs: [{ ...snapshot.manifest.tabs[0], id: 'rust-types', file: 'rust-types.json' }] }
    : url.includes('rust-types.json') ? graph : [] })))
  const ui = render(<App />)
  const resource = await ui.findByRole('button', { name: 'Resources1' })
  const exception = ui.getByRole('button', { name: 'Exceptions1' })
  const surface = ui.getByTestId('graph-surface')
  expect(surface.textContent).toContain('OrderResource')
  expect(surface.textContent).toContain('OrderFailure')
  fireEvent.click(resource); expect(surface.textContent).not.toContain('OrderResource')
  fireEvent.click(exception); expect(surface.textContent).not.toContain('OrderFailure')
  fireEvent.click(ui.getByRole('button', { name: 'All' }))
  expect(surface.textContent).toContain('OrderResource')
  expect(surface.textContent).toContain('OrderFailure')
  fireEvent.click(ui.getByRole('button', { name: 'None' }))
  expect(surface.textContent).toBe('')
})

test('Rust cards use explicit palettes, layout geometry and export styles', () => {
  for (const node of graph.nodes) {
    for (const colors of [ACCENT_COLORS, ACCENT_COLORS_LIGHT, BG_COLORS, BG_COLORS_LIGHT]) expect(colors[node.type]).toMatch(/^#[0-9a-f]{6}$/i)
    const layout = buildLayoutNode(node)
    expect(layout.width).toBeGreaterThan(0)
    expect(layout.height).toBeGreaterThan(0)
    expect(graphToMermaid(graph, 'Rust')).toContain(`classDef cls_${node.type} fill:${BG_COLORS[node.type]},stroke:${ACCENT_COLORS[node.type]}`)
  }
})
