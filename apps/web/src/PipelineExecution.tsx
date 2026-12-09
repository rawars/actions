import { useDeferredValue, useId, useRef, useState } from 'react'
import { Check, ChevronDown, Clock3, FileText, List, LoaderCircle, Minus, Search, X } from 'lucide-react'
import { Button } from './components/ui/button'
import { Input } from './components/ui/input'
import type { Job } from './ProjectHub'
export type PipelineStep={id:string;name:string;kind:string;status:string;started_at_ms:number|null;finished_at_ms:number|null;logs:string[]}
export type PipelineRun={file:string;digest:string;version:number;steps:PipelineStep[]}
const names:Record<string,string>={pending:'Pendiente',running:'En curso',passed:'Correcto',failed:'Fallido',skipped:'Omitido',interrupted:'Interrumpido',recovery_pending:'Recuperación pendiente'}
const elapsed=(step:PipelineStep)=>step.started_at_ms===null?'—':`${(Math.max(0,(step.finished_at_ms??Date.now())-step.started_at_ms)/1000).toLocaleString('es',{maximumFractionDigits:1})} s`
function StageIcon({status}:{status:string}){
 return status==='running'?<LoaderCircle size={15} className="spin" aria-hidden="true"/>:status==='passed'?<Check size={15} aria-hidden="true"/>:status==='failed'||status==='interrupted'||status==='recovery_pending'?<X size={15} aria-hidden="true"/>:status==='skipped'?<Minus size={15} aria-hidden="true"/>:<Clock3 size={15} aria-hidden="true"/>
}
const lines=(logs:string[])=>logs.flatMap(line=>line.split('\n'))
function Highlight({text,query}:{text:string;query:string}){
 if(!query)return text
 const lower=text.toLocaleLowerCase(),parts=[]
 let from=0,index=lower.indexOf(query)
 while(index>=0){parts.push(text.slice(from,index),<mark key={index}>{text.slice(index,index+query.length)}</mark>);from=index+query.length;index=lower.indexOf(query,from)}
 parts.push(text.slice(from));return parts
}
function LogLines({logs,query,label,empty}:{logs:string[];query:string;label:string;empty:string}){
 const visible=lines(logs).map((text,index)=>({text,number:index+1})).filter(line=>!query||line.text.toLocaleLowerCase().includes(query))
 return <div className="execution-log-lines" role="region" aria-label={label} tabIndex={0}>{visible.length?visible.map(line=><div className="execution-log-line" key={line.number}><span aria-hidden="true" className="execution-line-number">{line.number}</span><code><Highlight text={line.text} query={query}/></code></div>):<p className="execution-log-empty">{query?'No hay líneas que coincidan con la búsqueda.':empty}</p>}</div>
}
export function PipelineExecution({run,logs=[],legacyLabel}:{run:PipelineRun;logs?:string[];legacyLabel?:string}){
 const [selected,setSelected]=useState<string|null>(null),[open,setOpen]=useState<Record<string,boolean>>({}),[search,setSearch]=useState(''),[searchOpen,setSearchOpen]=useState<Record<string,boolean>>({})
 const query=useDeferredValue(search.trim().toLocaleLowerCase()),id=useId(),sections=useRef<Record<string,HTMLDetailsElement|null>>({})
 const all=selected==='all'||selected===null&&run.steps.every(s=>s.status==='skipped')
 const current=run.steps.find(s=>s.id===selected)??run.steps.find(s=>s.status==='running')??run.steps.find(s=>s.status==='failed'||s.status==='interrupted'||s.status==='recovery_pending')??[...run.steps].reverse().find(s=>s.status==='passed')??run.steps[0]
 const matches=lines(all?logs:run.steps.flatMap(s=>s.logs)).filter(line=>line.toLocaleLowerCase().includes(query)).length
 function choose(step:PipelineStep){setSelected(step.id);setOpen(value=>({...value,[step.id]:true}));setSearchOpen(value=>({...value,[step.id]:true}));requestAnimationFrame(()=>sections.current[step.id]?.scrollIntoView?.({block:'nearest',behavior:'instant'}))}
 return <section className="execution-viewer" aria-label={legacyLabel?'Registro del despliegue':'Ejecución del pipeline'}>
  <aside className="execution-navigation" aria-label="Etapas del pipeline">
   <div className="execution-navigation-heading">Ejecución</div>
   <button type="button" aria-pressed={all} onClick={()=>setSelected('all')} className="execution-nav-all"><List size={15} aria-hidden="true"/>Todos los logs</button>
   <div className="execution-navigation-heading">Etapas</div>
   {run.steps.map((step,index)=><button key={step.id} type="button" aria-pressed={!all&&current?.id===step.id} onClick={()=>choose(step)} className={`execution-nav-step stage-${step.status}`}><StageIcon status={step.status}/><span><strong>{index+1}. {step.name}</strong><small>{names[step.status]??step.status}</small></span></button>)}
   <Button className="execution-follow" size="sm" variant="outline" aria-pressed={selected===null} onClick={()=>{setSelected(null);setOpen({});setSearchOpen({})}}><LoaderCircle size={14} aria-hidden="true"/>Seguir ejecución</Button>
   {run.file&&<div className="execution-source"><FileText size={14} aria-hidden="true"/><code>{run.file}</code><span title={run.digest}>SHA-256 {run.digest.slice(0,12)}</span></div>}
  </aside>
  <div className="execution-output">
   <header className="execution-output-heading"><div><h3>{all?'Todos los logs':legacyLabel?'Registro del despliegue':'Etapas del pipeline'}</h3><p>{all?'Salida general de esta ejecución':current?`${names[current.status]??current.status} · ${current.name}`:'Sin etapas registradas'}</p></div><div className="execution-search"><Search size={15} aria-hidden="true"/><label className="sr-only" htmlFor={`${id}-search`}>Buscar en logs</label><Input id={`${id}-search`} type="search" placeholder="Buscar en logs…" value={search} onChange={e=>{setSearch(e.target.value);setSearchOpen({})}}/></div></header>
   {search.trim()&&<p className="execution-search-result" role="status">{matches} {matches===1?'línea encontrada':'líneas encontradas'}</p>}
   {all?<LogLines logs={logs} query={query} label={legacyLabel??'Logs completos del pipeline'} empty="Esta ejecución aún no tiene logs."/>:<div className="execution-stage-list">{run.steps.map(step=><details key={step.id} ref={element=>{sections.current[step.id]=element}} open={query?(searchOpen[step.id]??true):(open[step.id]??current?.id===step.id)} className={`execution-stage stage-${step.status}`}><summary onClick={event=>{event.preventDefault();if(query)setSearchOpen(value=>({...value,[step.id]:!(value[step.id]??true)}));else setOpen(value=>({...value,[step.id]:!(value[step.id]??current?.id===step.id)}))}}><ChevronDown size={15} aria-hidden="true"/><StageIcon status={step.status}/><span className="execution-stage-name">{step.name}</span><span className="execution-stage-status">{names[step.status]??step.status}</span><time>{elapsed(step)}</time></summary><LogLines logs={step.logs} query={query} label={legacyLabel??`Logs de etapa ${step.name}`} empty={step.status==='pending'?'Esta etapa aún no se ha ejecutado.':step.status==='skipped'?'Esta etapa se omitió.':step.status==='running'?'Esperando salida del contenedor…':'Esta etapa no produjo salida.'}/></details>)}</div>}
  </div>
 </section>
}
export function DeploymentExecution({job}:{job:Job}){
 if(job.pipeline)return <PipelineExecution key={job.id} run={job.pipeline} logs={job.logs}/>
 const active=['downloading','testing','building','starting','checking'].includes(job.status)
 const status=active?'running':['ready','superseded'].includes(job.status)?'passed':job.status==='queued'?'pending':job.status
 const step:PipelineStep={id:'deployment',name:job.rollback_of?'Rollback':'Construcción y despliegue',kind:'deploy',status,started_at_ms:job.status==='queued'?null:job.created_at*1000,finished_at_ms:active?null:job.updated_at*1000,logs:job.logs}
 return <PipelineExecution key={job.id} run={{file:'',digest:'',version:1,steps:[step]}} logs={job.logs} legacyLabel="Logs de construcción"/>
}
