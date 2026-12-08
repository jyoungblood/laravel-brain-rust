import type { TabEntry } from '../types/graph'

function slug(value: string): string {
  return value.normalize('NFKD').replace(/\p{M}+/gu, '').toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, '-').replace(/^-+|-+$/g, '')
}

/** URL aliases only: graph IDs, tab files and MCP identifiers stay unchanged. */
export function tabUrls(tabs: readonly TabEntry[]) {
  const byId = new Map<string, string>()
  const byUrl = new Map<string, TabEntry>()
  const legacy = new Map(tabs.map(tab => [tab.id, tab]))
  const bases = new Map(tabs.map(tab => {
    const category = tab.category?.toLowerCase()
    const label = category && category !== 'route' ? `${category} ${tab.label}` : tab.label
    return [tab.id, slug(label) || 'tab']
  }))
  const counts = new Map<string, number>()
  for (const base of bases.values()) counts.set(base, (counts.get(base) ?? 0) + 1)

  // Ordering must not affect bookmarks, including names that resemble legacy IDs.
  for (const tab of [...tabs].sort((a, b) => a.id < b.id ? -1 : a.id > b.id ? 1 : 0)) {
    const base = bases.get(tab.id)!
    let url = base
    if (counts.get(base)! > 1 || (legacy.has(base) && base !== tab.id)) {
      // Slugs contain no double hyphens, reserving this separator for collisions.
      url = `${base}--${encodeURIComponent(tab.id)}`
    }
    while ((legacy.has(url) && url !== tab.id) || byUrl.has(url)) url += '-'
    byId.set(tab.id, url)
    byUrl.set(url, tab)
  }

  return {
    forTab: (tab: TabEntry) => byId.get(tab.id) ?? tab.id,
    resolve: (value: string | null) => value === null ? undefined : legacy.get(value) ?? byUrl.get(value),
  }
}
