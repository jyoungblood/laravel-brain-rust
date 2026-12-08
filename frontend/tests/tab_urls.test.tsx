import { describe, expect, test } from 'vitest'
import { tabUrls } from '../src/utils/tabUrls'
import type { TabEntry } from '../src/types/graph'

function tab(id: string, label: string, category = 'Route'): TabEntry {
  return { id, label, category, file: `.graph-${id}.json`, routeCount: 1, nodeCount: 1, edgeCount: 0 }
}

describe('readable tab URL aliases', () => {
  test('uses method/path slugs and category-prefixed non-route names', () => {
    const tabs = [tab('route-123', 'GET /api/tickets/{ticket}'), tab('root', 'GET /'),
      tab('cmd', 'tickets:count', 'Command'), tab('erd--models', 'Models', 'ERD')]
    const urls = tabUrls(tabs)
    expect(tabs.map(urls.forTab)).toEqual(['get-api-tickets-ticket', 'get', 'command-tickets-count', 'erd-models'])
    expect(tabs.map(t => urls.resolve(urls.forTab(t)))).toEqual(tabs)
    expect(tabs.map(t => urls.resolve(t.id))).toEqual(tabs)
  })

  test('disambiguates punctuation, case and identical-label collisions independently of manifest order', () => {
    const tabs = [tab('route-a', 'GET /tickets/{id}'), tab('route-b', 'GET /tickets/:id'),
      tab('route-c', 'GET /Tickets/id'), tab('route-d', 'GET /tickets/{id}')]
    const urls = tabUrls(tabs)
    const reversed = tabUrls([...tabs].reverse())
    expect(new Set(tabs.map(urls.forTab)).size).toBe(tabs.length)
    for (const t of tabs) {
      expect(urls.forTab(t)).toBe(`get-tickets-id--${t.id}`)
      expect(reversed.forTab(t)).toBe(urls.forTab(t))
      expect(urls.resolve(urls.forTab(t))).toBe(t)
      expect(urls.resolve(t.id)).toBe(t)
    }
    expect(urls.resolve('get-tickets-id')).toBeUndefined()
  })

  test('reserves legacy identifiers even when a readable name or suffix resembles one', () => {
    const tabs = [tab('route-a', 'GET /a'), tab('get-a', 'GET /b'),
      tab('get-a--route-a', 'GET /c'), tab('route-a-', 'GET /a')]
    const urls = tabUrls(tabs)
    expect(new Set(tabs.map(urls.forTab)).size).toBe(tabs.length)
    for (const t of tabs) {
      expect(urls.resolve(t.id)).toBe(t)
      expect(urls.resolve(urls.forTab(t))).toBe(t)
    }
  })

  test('handles Unicode, empty names and URL-sensitive IDs without losing identity', () => {
    const tabs = [tab('café', 'GET /café'), tab('cafe', 'GET /cafe'),
      tab('jp', 'GET /東京'), tab('空 &?/one', ''), tab('blank-two', '!!!')]
    const urls = tabUrls(tabs)
    expect(urls.forTab(tabs[2])).toBe('get-東京')
    expect(new Set(tabs.map(urls.forTab)).size).toBe(tabs.length)
    for (const t of tabs) {
      const params = new URLSearchParams({ tab: urls.forTab(t) })
      expect(urls.resolve(new URLSearchParams(params.toString()).get('tab'))).toBe(t)
    }
  })

  test('never selects a default tab for absent or unknown links', () => {
    const urls = tabUrls([tab('route-a', 'GET /a')])
    for (const value of [null, '', 'missing', '__proto__']) expect(urls.resolve(value)).toBeUndefined()
  })
})
