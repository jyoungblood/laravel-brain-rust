import { afterEach, expect, test, vi } from 'vitest'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { render, cleanup, fireEvent } from '@testing-library/react'
import { renderToStaticMarkup } from 'react-dom/server'
import { Sidebar } from '../src/components/Sidebar'
import { buildSequenceDiagram } from '../src/utils/sequenceUtils'
import { membershipsOf } from '../src/utils/graphRegions'
import type { GraphData } from '../src/types/graph'

const snapshot = JSON.parse(readFileSync(resolve(process.cwd(), '../artifacts/lifecycle.json'), 'utf8'))
const graph: GraphData = snapshot.graph
const noop = () => {}
afterEach(() => { cleanup(); vi.unstubAllGlobals() })
test('every generated node renders in the upstream inspector in both themes', () => {
  for (const theme of ['dark', 'light'] as const) {
    for (const node of graph.nodes) {
      const html = renderToStaticMarkup(<Sidebar selectedId={node.id} graphData={graph} theme={theme} onClose={noop} onStressChange={noop} />)
      expect(html.length, `${theme}: ${node.id}`).toBeGreaterThan(0)
    }
  }
})
test('Rust source inspection sends the original viewer API request', async () => {
  vi.stubGlobal('fetch', vi.fn(async (url: string) => ({ ok: true, json: async () => url.includes('file-history') ? { history: null } : { content: 'pub async fn load() {}' } })))
  const { getByRole, findByText } = render(<Sidebar selectedId="fn::crate::services::load" graphData={graph} theme="dark" onClose={noop} onStressChange={noop} />)
  fireEvent.click(getByRole('button', { name: 'Source' }))
  await findByText('src/lib.rs')
  expect(fetch).toHaveBeenCalledWith(expect.stringContaining('api/source?path=src%2Flib.rs'))
})
test('route sequence and transaction rendering consume native Rust graph data', () => {
  const route = graph.nodes.find(n => n.id === 'route::POST::/api/orders')!
  const sequence = buildSequenceDiagram(route.id, graph)
  expect(sequence.actors.some(a => a.id === "type::crate::jobs::SendReceipt")).toBe(true)
  expect(graph.nodes.flatMap(n => membershipsOf(n)).some(r => r.kind === 'transaction')).toBe(true)
})

if (process.env.BRAIN_EXTRA_SNAPSHOT) {
  const extra: GraphData = JSON.parse(readFileSync(process.env.BRAIN_EXTRA_SNAPSHOT, 'utf8')).graph
  test('real application nodes render through the original inspector', () => {
    for (const theme of ['light', 'dark'] as const) {
      for (const node of extra.nodes) {
        expect(() => renderToStaticMarkup(<Sidebar selectedId={node.id} graphData={extra} theme={theme} onClose={noop} onStressChange={noop} />), `${theme}: ${node.id}`).not.toThrow()
      }
    }
  })
}
