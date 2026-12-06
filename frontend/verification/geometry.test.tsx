import { expect, test } from 'vitest'
import { readFileSync } from 'node:fs'
import { buildLayoutNode, layoutDagre, type LayoutEdge } from '../src/utils/graphLayoutD3'
import type { GraphData } from '../src/types/graph'

// Optional real-application differential gate: read artifacts from two independent
// collectors; normalize language-specific IDs and ordering, not graph structure.
if (process.env.BRAIN_PHP_ERD && process.env.BRAIN_RUST_SNAPSHOT) {
  const php: GraphData = JSON.parse(readFileSync(process.env.BRAIN_PHP_ERD, 'utf8'))
  const rust: GraphData = JSON.parse(readFileSync(process.env.BRAIN_RUST_SNAPSHOT, 'utf8')).tabs['erd--models']
  const shared = new Set(php.nodes.map(n => n.label))
  function geometry(graph: GraphData, direction: 'TB' | 'LR') {
    const names = new Map(graph.nodes.map(n => [n.id, n.label]))
    const nodes = graph.nodes.filter(n => shared.has(n.label))
      .sort((a, b) => a.label.localeCompare(b.label))
      .map(n => buildLayoutNode({ ...n.data, id: n.label, label: n.label, type: n.type }))
    const edges: LayoutEdge[] = graph.edges
      .filter(e => shared.has(names.get(e.source)!) && shared.has(names.get(e.target)!))
      .map(e => {
        const source = names.get(e.source)!, target = names.get(e.target)!
        const id = `${source}|${e.label}|${target}`
        return { id, source, target, data: { id, source, target, label: e.label, type: e.type } }
      }).sort((a,b) => a.id.localeCompare(b.id))
    layoutDagre(nodes, edges, direction)
    return { nodes: nodes.map(({id,x,y,width,height}) => ({id,x,y,width,height})), edges: edges.map(({data})=>data) }
  }
  test.each(['TB', 'LR'] as const)('PHP and Rust shared ERD produce identical %s geometry', direction => {
    expect(geometry(rust, direction)).toEqual(geometry(php, direction))
    expect(rust.nodes.every(n => !n.data.regions || (n.data.regions as unknown[]).length === 0)).toBe(true)
  })
} else {
  throw new Error('Set BRAIN_PHP_ERD and BRAIN_RUST_SNAPSHOT to run the real-application ERD comparison')
}
