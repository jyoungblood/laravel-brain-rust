import { useEffect, useState } from 'react'
interface Note { code: string; subject?: string; message?: string }
/** Source analysis must expose uncertainty beside the graph, not only in a separate report. */
export function AnalysisNotes() {
  const [notes,setNotes]=useState<Note[]|null>(null)
  const [failed,setFailed]=useState(false)
  useEffect(()=>{
    const controller=new AbortController()
    fetch(import.meta.env.BASE_URL+'diagnostics.json',{signal:controller.signal})
      .then(async response=>{if(!response.ok)throw new Error('Coverage unavailable');return response.json()})
      .then(value=>{
        if(!Array.isArray(value))throw new Error('Invalid analysis notes')
        setNotes(value.filter((n:Note)=>!['source_analysis_scope','source_routes','external_security_report'].includes(n.code)
          && !(n.code==='conditional_source' && n.subject?.endsWith('::tests'))))
      })
      .catch(error=>{if(error.name!=='AbortError')setFailed(true)})
    return ()=>controller.abort()
  },[])
  return <details style={{flexShrink:0,padding:'5px 16px',fontSize:12,color:'var(--dim)',background:'var(--panel)',borderBottom:'1px solid var(--border)'}}>
    <summary style={{cursor:'pointer'}}>Source scan · {failed?'analysis notes unavailable':notes===null?'loading analysis notes':notes.length?`${notes.length} unresolved ${notes.length===1?'item':'items'}`:'no unresolved items reported'}</summary>
    <p style={{margin:'8px 0'}}>Declarations and supported source patterns are analyzed without running your application. Runtime choices and unsupported macros can leave missing edges. No findings does not establish security.</p>
    {notes?.map((note,index)=><p key={index} style={{margin:'6px 0',overflowWrap:'anywhere'}}><strong>{note.subject??note.code}</strong> — {note.message??note.code}</p>)}
  </details>
}
