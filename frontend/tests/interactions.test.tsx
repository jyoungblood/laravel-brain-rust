import { afterEach, expect, test, vi } from 'vitest'
import { act, cleanup, fireEvent, render, renderHook } from '@testing-library/react'
import { readFileSync } from 'node:fs'
import mermaid from 'mermaid'
import { Toolbar } from '../src/components/Toolbar'
import { FilterPanel } from '../src/components/FilterPanel'
import { TabBar } from '../src/components/TabBar'
import { ExportModal } from '../src/components/ExportModal'
import { AnalysisNotes } from '../src/components/AnalysisNotes'
import { useTheme } from '../src/hooks/useTheme'
import { graphToMermaid, flowStepsToMermaid } from '../src/utils/exportUtils'
import type { GraphData, FlowStep, TabEntry } from '../src/types/graph'
const snapshot=JSON.parse(readFileSync('../artifacts/lifecycle.json','utf8'))
const graph:GraphData=snapshot.graph
afterEach(()=>{cleanup();vi.useRealTimers();vi.restoreAllMocks();vi.unstubAllGlobals();localStorage.clear()})
test('search, keyboard focus, theme and risk toolbar actions',async()=>{
  vi.useFakeTimers()
  const search=vi.fn(),theme=vi.fn(),risk=vi.fn()
  const ui=render(<Toolbar nodeCount={46} edgeCount={55} visibleCount={46} activeTabLabel="Fixture" graphData={graph} highRiskCount={2} onOpenRisks={risk} theme="dark" onSearch={search} onToggleTheme={theme} graphRef={{current:null}} />)
  const input=ui.getByPlaceholderText('Search routes, nodes, files…')
  fireEvent.keyDown(window,{key:'k',ctrlKey:true});expect(document.activeElement).toBe(input)
  fireEvent.change(input,{target:{value:'Order'}})
  await act(()=>vi.advanceTimersByTimeAsync(260));expect(search).toHaveBeenLastCalledWith('Order')
  fireEvent.keyDown(window,{key:'Escape'});expect(document.activeElement).not.toBe(input)
  fireEvent.click(ui.getByRole('button',{name:'☀'}));expect(theme).toHaveBeenCalledOnce()
  fireEvent.click(ui.getByRole('button',{name:/High-risk/}));expect(risk).toHaveBeenCalledOnce()
  fireEvent.click(ui.getByRole('button',{name:'↧'}));fireEvent.click(ui.getByRole('button',{name:'Copy Mermaid'}))
  expect(ui.getByRole('heading',{name:/Full Lifecycle Graph/})).toBeDefined()
})
test('filters and tab selection preserve graph identities',()=>{
  const toggle=vi.fn(),all=vi.fn(),none=vi.fn(),select=vi.fn()
  const ui=render(<><FilterPanel visibleTypes={new Set(['route','transaction'])} counts={{route:1,transaction:2}} onToggle={toggle} onShowAll={all} onHideAll={none}/><TabBar groups={[{name:'Fixture',list:snapshot.manifest.tabs as TabEntry[]}]} activeId={null} loadingId={null} onSelect={select}/></>)
  fireEvent.click(ui.getByRole('button',{name:'Transactions2'}));expect(toggle).toHaveBeenCalledWith('transaction')
  fireEvent.click(ui.getByRole('button',{name:'None'}));expect(none).toHaveBeenCalledOnce()
  fireEvent.click(ui.getByRole('button',{name:'All'}));expect(all).toHaveBeenCalledOnce()
  const tab=snapshot.manifest.tabs[0]
  fireEvent.click(ui.getByRole('button',{name:`${tab.label}${tab.routeCount}`}));expect(select).toHaveBeenCalledWith(tab)
})
test('theme persists across mounts',()=>{
  localStorage.setItem('lb-theme','light')
  const hook=renderHook(()=>useTheme());expect(hook.result.current.theme).toBe('light')
  act(()=>hook.result.current.toggle());expect(localStorage.getItem('lb-theme')).toBe('dark')
  expect(document.documentElement.dataset.theme).toBe('dark');hook.unmount()
  expect(renderHook(()=>useTheme()).result.current.theme).toBe('dark')
})
test('export copies, downloads, and closes without network calls',async()=>{
  const copy=vi.fn().mockResolvedValue(undefined),close=vi.fn(),click=vi.spyOn(HTMLAnchorElement.prototype,'click').mockImplementation(()=>{})
  Object.defineProperty(navigator,'clipboard',{value:{writeText:copy},configurable:true})
  const create=vi.fn(()=> 'blob:fixture')
  vi.stubGlobal('URL',Object.assign(URL,{createObjectURL:create,revokeObjectURL:vi.fn()}))
  const ui=render(<ExportModal mermaidCode={'flowchart TD\n A-->B'} filename="fixture.mmd" title="Export" onClose={close}/>)
  await act(async()=>fireEvent.click(ui.getByRole('button',{name:/Copy Code/})))
  expect(copy).toHaveBeenCalledWith('flowchart TD\n A-->B')
  fireEvent.click(ui.getByRole('button',{name:/Download .mmd/}));expect(create).toHaveBeenCalledOnce();expect(click).toHaveBeenCalledOnce()
  expect((click.mock.instances[0] as HTMLAnchorElement).download).toBe('fixture.mmd')
  fireEvent.keyDown(window,{key:'Escape'});expect(close).toHaveBeenCalledOnce()
})
test('actual Mermaid parser accepts every tab and extracted method flow',async()=>{
  mermaid.initialize({startOnLoad:false})
  for(const [id,tab] of Object.entries(snapshot.tabs)) expect(await mermaid.parse(graphToMermaid(tab as GraphData,id)),id).toBeTruthy()
  for(const node of graph.nodes) {
    const steps=node.data.flowSteps as FlowStep[]|undefined
    if(steps?.length) expect(await mermaid.parse(flowStepsToMermaid(steps,node.label)),node.id).toBeTruthy()
  }
})

test('analysis uncertainty is visible and fetch failures never look like a clean scan',async()=>{
  vi.stubGlobal('fetch',vi.fn(async()=>({ok:true,json:async()=>[{code:'source_analysis_scope'},{code:'opaque_macro',subject:'handler',message:'Macro target unresolved'}]})))
  const ui=render(<AnalysisNotes/>);await ui.findByText('Source scan · 1 unresolved item')
  expect(ui.getByText(/Macro target unresolved/)).toBeDefined();ui.unmount()
  vi.stubGlobal('fetch',vi.fn(async()=>({ok:false})))
  await render(<AnalysisNotes/>).findByText('Source scan · analysis notes unavailable')
})
