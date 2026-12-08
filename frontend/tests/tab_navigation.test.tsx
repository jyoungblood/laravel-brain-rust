import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import App from '../src/App'
import type { GraphData, GraphElement, TabEntry } from '../src/types/graph'

// Keep the actual App, manifest fetching, graph loading/cache and History API.
vi.mock('../src/components/GraphView', () => ({ GraphView: ({ elements }: { elements: GraphElement[] }) => <div data-testid="graph">{elements.map(e => e.data.label).join(',')}</div> }))
vi.mock('../src/components/Sidebar', () => ({ Sidebar: () => null }))
vi.mock('../src/components/LeftSidebar', () => ({ LeftSidebar: ({ tabs, activeId, onSelect }: { tabs: TabEntry[]; activeId: string | null; onSelect: (tab: TabEntry) => void }) => <div><span data-testid="active">{activeId ?? 'none'}</span>{tabs.map(t => <button key={t.id} data-testid={t.id} onClick={() => onSelect(t)}>{t.label}</button>)}</div> }))
vi.mock('../src/components/Toolbar', () => ({ Toolbar: () => null }))
vi.mock('../src/components/AnalysisNotes', () => ({ AnalysisNotes: () => null }))

afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); localStorage.clear(); window.history.replaceState({}, '', '/') })

const tabs: TabEntry[] = [
  { id: 'route-111', label: 'GET /api/tickets', category: 'Route', file: '.graph-route-111.json', routeCount: 1, nodeCount: 1, edgeCount: 0 },
  { id: 'route-222', label: 'POST /api/tickets', category: 'Route', file: '.graph-route-222.json', routeCount: 1, nodeCount: 1, edgeCount: 0 },
  { id: 'route-333', label: 'GET /tickets/{id}', category: 'Route', file: '.graph-route-333.json', routeCount: 1, nodeCount: 1, edgeCount: 0 },
  { id: 'route-444', label: 'GET /tickets/:id', category: 'Route', file: '.graph-route-444.json', routeCount: 1, nodeCount: 1, edgeCount: 0 },
]

function setup(url: string) {
  window.history.replaceState({}, '', url)
  const fetcher = vi.fn(async (path: string) => {
    if (path.endsWith('.graph-manifest.json')) return { ok: true, json: async () => ({ tabs }) }
    const t = tabs.find(t => path.endsWith(t.file))
    if (!t) throw new Error(`Unexpected graph request: ${path}`)
    const graph: GraphData = { meta: { project: 'urls', analyzedAt: '', nodeCount: 1, edgeCount: 0 },
      nodes: [{ id: t.id, label: `Graph ${t.id}`, type: 'route', data: {} }], edges: [] }
    return { ok: true, json: async () => graph }
  })
  vi.stubGlobal('fetch', fetcher)
  return { ui: render(<App />), fetcher }
}

async function traverse(direction: 'back' | 'forward') {
  await act(async () => {
    await new Promise<void>(resolve => {
      window.addEventListener('popstate', () => resolve(), { once: true })
      window.history[direction]()
    })
  })
}

test('new selections use readable URLs while retaining graph filenames and other URL parts', async () => {
  const { ui, fetcher } = setup('/_laravel-brain/?keep=yes#details')
  fireEvent.click(await ui.findByTestId('route-111'))
  await ui.findByText('Graph route-111')
  expect(window.location.search).toBe('?keep=yes&tab=get-api-tickets')
  expect(window.location.hash).toBe('#details')
  expect(fetcher.mock.calls.some(([path]) => path.endsWith('.graph-route-111.json'))).toBe(true)
  const length = window.history.length
  fireEvent.click(ui.getByTestId('route-111'))
  expect(window.history.length).toBe(length)
})

test.each(['get-api-tickets', 'route-111'])('direct link and refresh restore %s without adding history', async value => {
  const push = vi.spyOn(window.history, 'pushState')
  const { ui, fetcher } = setup(`/_laravel-brain/?tab=${value}&keep=yes#details`)
  await ui.findByText('Graph route-111')
  expect(push).not.toHaveBeenCalled()
  expect(new URLSearchParams(window.location.search).get('tab')).toBe('get-api-tickets')
  expect(window.location.hash).toBe('#details')
  ui.unmount()
  const refreshed = render(<App />)
  await refreshed.findByText('Graph route-111')
  expect(push).not.toHaveBeenCalled()
  expect(fetcher.mock.calls.filter(([path]) => path.endsWith('.graph-route-111.json'))).toHaveLength(2)
})

test('back and forward restore readable tabs and the empty landing page without creating history', async () => {
  const { ui } = setup('/_laravel-brain/?keep=yes')
  fireEvent.click(await ui.findByTestId('route-111'))
  await ui.findByText('Graph route-111')
  fireEvent.click(ui.getByTestId('route-222'))
  await ui.findByText('Graph route-222')
  const push = vi.spyOn(window.history, 'pushState')
  await traverse('back')
  await ui.findByText('Graph route-111')
  await traverse('back')
  await waitFor(() => expect(ui.getByTestId('active').textContent).toBe('none'))
  expect(ui.queryByTestId('graph')).toBeNull()
  await traverse('forward')
  await ui.findByText('Graph route-111')
  await traverse('forward')
  await ui.findByText('Graph route-222')
  expect(push).not.toHaveBeenCalled()
})

test('history accepts old hashed bookmarks and clears an unknown tab', async () => {
  const { ui } = setup('/_laravel-brain/?tab=get-api-tickets')
  await ui.findByText('Graph route-111')
  const push = vi.spyOn(window.history, 'pushState')
  for (const [value, expected] of [['route-222', 'route-222'], ['missing', 'none'], ['get-api-tickets', 'route-111']]) {
    await act(async () => {
      window.history.replaceState({}, '', `?tab=${value}`)
      window.dispatchEvent(new PopStateEvent('popstate'))
    })
    await waitFor(() => expect(ui.getByTestId('active').textContent).toBe(expected))
    if (expected === 'none') expect(ui.queryByTestId('graph')).toBeNull()
    else await ui.findByText(`Graph ${expected}`)
  }
  expect(push).not.toHaveBeenCalled()
})

test('colliding readable links select distinct tabs after refresh and back navigation', async () => {
  const { ui } = setup('/_laravel-brain/')
  fireEvent.click(await ui.findByTestId('route-333'))
  await ui.findByText('Graph route-333')
  expect(new URLSearchParams(window.location.search).get('tab')).toBe('get-tickets-id--route-333')
  fireEvent.click(ui.getByTestId('route-444'))
  await ui.findByText('Graph route-444')
  expect(new URLSearchParams(window.location.search).get('tab')).toBe('get-tickets-id--route-444')
  ui.unmount()
  const refreshed = render(<App />)
  await refreshed.findByText('Graph route-444')
  await traverse('back')
  await refreshed.findByText('Graph route-333')
})
