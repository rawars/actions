import { AppLink } from './AppLink'
import { PipelineExecution } from './PipelineExecution'
import type { PipelineRun } from './PipelineExecution'
import { useEffect, useState } from 'react'
import { ArrowLeft, Check, ChevronRight, Container, ExternalLink, GitBranch, LoaderCircle, RefreshCw } from 'lucide-react'
import { Button } from './components/ui/button'
import { api } from './github'
type Deployment = {pipeline?:PipelineRun|null;id:string;repository:string;sha:string;status:string;created_at:number;updated_at:number;logs:string[];url:string|null;container:string|null}
const names: Record<string,string> = {queued:'En cola',downloading:'Descargando código',testing:'Ejecutando tests',building:'Construyendo imagen',starting:'Iniciando contenedor',checking:'Comprobando respuesta',ready:'Listo',failed:'Fallido',superseded:'Reemplazado',interrupted:'Interrumpido',recovery_pending:'Recuperación pendiente'}
const stages = ['queued','downloading','building','starting','checking','ready']
export default function Deployments() {
 const [data,setData] = useState<Deployment[]>([])
 const [selected,setSelected] = useState<string|null>(null)
 const [error,setError] = useState('')
 const [loading,setLoading] = useState(true)
 const [retry,setRetry] = useState(0)
 const [runtime,setRuntime] = useState(false)
 const [runtimeLogs,setRuntimeLogs] = useState('')
 useEffect(() => {
  const controller = new AbortController();let running = false
  async function load() {if(running)return;running=true;try{const response=await api<{deployments:Deployment[]}>('/api/deployments',{signal:controller.signal});if(!controller.signal.aborted){setData(response.deployments);setError('')}}catch(e){if(!controller.signal.aborted)setError(e instanceof Error?e.message:'No se pudieron cargar los despliegues.')}finally{running=false;if(!controller.signal.aborted)setLoading(false)}}
  void load();const timer=setInterval(()=>void load(),5000);return()=>{controller.abort();clearInterval(timer)}
 },[retry])
 const current=data.find(d=>d.id===selected)??data[0]
 useEffect(()=>{
  const controller = new AbortController();let running=false
  async function load(){if(!runtime || !current?.container || running)return;running=true;try{const value=await api<{logs:string}>(`/api/deployments/${current.id}/logs`,{signal:controller.signal});if(!controller.signal.aborted)setRuntimeLogs(value.logs||'El contenedor aún no ha emitido logs.')}catch(e){if(!controller.signal.aborted)setRuntimeLogs(e instanceof Error?e.message:'No se pudieron leer los logs.')}finally{running=false}}
  void load();const timer=setInterval(()=>void load(),5000);return()=>{controller.abort();clearInterval(timer)}
 },[runtime,current?.id,current?.container])
 return <div className="app-shell"><header className="workspace-header"><AppLink className="brand" href="/"><span className="brand-mark"><Container size={19}/></span>actions</AppLink><Button asChild variant="outline" size="sm"><AppLink href="/new">Nuevo proyecto</AppLink></Button></header><main className="deployments-main"><AppLink className="back-link" href="/"><ArrowLeft size={14}/> Proyectos</AppLink><div className="deployments-title"><div className="page-title"><h1>Despliegues</h1><p>Del commit al contenedor. Cada etapa, a la vista.</p></div><Button variant="outline" onClick={()=>setRetry(v=>v+1)}><RefreshCw size={14}/>Actualizar</Button></div>
 {error && <div className="notice" role="alert">{error} <AppLink href="/api/github/connect">Conectar GitHub</AppLink></div>}
 {loading ? <p role="status" className="loading-line"><LoaderCircle className="spin" size={16}/>Cargando despliegues…</p> : !current ? <section className="deployment-empty"><Container size={30}/><h2>Todo listo para tu primer despliegue.</h2><p>Activa Docker en la configuración de un proyecto y envía un nuevo commit. La consulta periódica iniciará la construcción.</p><Button asChild><AppLink href="/new">Configurar proyecto <ChevronRight size={15}/></AppLink></Button></section> : <div className="deployment-layout"><aside className="deployment-history" aria-label="Historial de despliegues">{data.map(job=><button key={job.id} className={job.id===current.id?'active':''} onClick={()=>{setSelected(job.id);setRuntime(false);setRuntimeLogs('')}}><strong>{job.repository}</strong><span>{job.sha.slice(0,7)} · {names[job.status]??job.status}</span><time>{new Date(job.created_at*1000).toLocaleString('es')}</time></button>)}</aside><section className="deployment-detail"><div className="deployment-heading"><div><h2>{current.repository}</h2><p><GitBranch size={13}/>{current.sha.slice(0,7)}<span className="subtle-tag">{names[current.status]??current.status}</span></p></div>{current.url && current.status==='ready' && <Button asChild variant="outline" size="sm"><AppLink href={current.url} target="_blank" rel="noreferrer">Abrir aplicación <ExternalLink size={13}/></AppLink></Button>}</div>{!current.pipeline&&<ol className="deployment-stages">{stages.slice(1).map((stage,index)=>{const passed=current.status==='superseded'||stages.indexOf(current.status)>index+1;const active=current.status===stage;return <li key={stage} className={active?'active':passed?'complete':''}><span>{passed || stage==='ready'&&current.status==='ready'?<Check size={12}/>:active&&stage!=='ready'?<LoaderCircle size={12} className="spin"/>:index+1}</span>{names[stage]}</li>})}</ol>}
 {(current.status==='failed'||current.status==='interrupted')&&<p className="deployment-failure" role="alert">El despliegue no se completó. Revisa los logs; la versión anterior se conserva si estaba disponible.</p>}
 <div className="log-tabs"><button className={!runtime?'active':''} onClick={()=>setRuntime(false)}>Construcción y despliegue</button><button className={runtime?'active':''} disabled={!current.container} onClick={()=>setRuntime(true)}>Ejecución</button><span>Actualización cada 5 s</span></div>{!runtime&&current.pipeline?<PipelineExecution key={current.id} run={current.pipeline} logs={current.logs}/>:<pre className="deployment-console" aria-label={runtime?'Logs del contenedor':'Logs de construcción'}>{runtime?(runtimeLogs||'Cargando logs…'):current.logs.join('\n')}</pre>}
 {current.url && <p className="deployment-footnote">Dirección local del servidor: {current.url}. El contenedor se publica únicamente en la interfaz de loopback.</p>}
 </section></div>}
 </main></div>
}
