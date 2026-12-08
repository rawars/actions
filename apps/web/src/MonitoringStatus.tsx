import { useEffect, useState } from 'react'
import { LoaderCircle, RefreshCw } from 'lucide-react'
import { Button } from './components/ui/button'
import { api } from './github'
type Watch = {id:string;full_name:string;branch:string;last_sha:string;last_checked_at:number;next_check_at:number;last_error:string|null}
type Change = {id:string;watch_id:string;after:string;detected_at:number}
type Data = {watches:Watch[];changes:Change[];interval_seconds:number}
export default function MonitoringStatus() {
 const [data,setData] = useState<Data|null>(null)
 const [error,setError] = useState('')
 const [retry,setRetry] = useState(0)
 const [stopping,setStopping] = useState<string|null>(null)
 useEffect(() => {
  const controller = new AbortController()
  let running = false
  async function load() {
   if(running) return
   running = true
   try {const result = await api<Data>('/api/github/watches',{signal:controller.signal});if (!controller.signal.aborted) {setData(result);setError('')}}
   catch(e) {if(!controller.signal.aborted) setError(e instanceof Error ? e.message : 'No se pudo consultar la supervisión.')}
   finally {running = false}
  }
  void load(); const timer = setInterval(() => void load(),15000)
  return () => {clearInterval(timer);controller.abort()}
 },[retry])
 async function stop(id:string) {
  setStopping(id)
  try {await api(`/api/github/watches/${encodeURIComponent(id)}`,{method:'DELETE'});setRetry(v=>v+1)}
  catch(e) {setError(e instanceof Error ? e.message : 'No se pudo detener la consulta.')}
  finally {setStopping(null)}
 }
 return <section className="monitoring-status" aria-label="Supervisión de repositorios"><div className="section-heading"><h3>Consulta periódica</h3><Button type="button" variant="ghost" size="sm" onClick={() => setRetry(v=>v+1)} aria-label="Actualizar supervisión"><RefreshCw size={13}/></Button></div>
  {error ? <p role="alert" className="field-error">{error}</p> : !data ? <p role="status" className="loading-line"><LoaderCircle size={14} className="spin"/> Consultando estado…</p> : data.watches.length === 0 ? <p className="hint">No tienes ramas supervisadas.</p> : data.watches.map(watch => <div className="watch-row" key={watch.id}><div><strong>{watch.full_name}</strong><span>{watch.branch} · {watch.last_sha.slice(0,7)}</span><span>Última consulta: {new Date(watch.last_checked_at*1000).toLocaleString('es')}</span><span>Siguiente: {new Date(watch.next_check_at*1000).toLocaleTimeString('es')}</span>{watch.last_error && <span className="field-error">{watch.last_error}</span>}<span>{data.changes.filter(c=>c.watch_id===watch.id).length} {data.changes.filter(c=>c.watch_id===watch.id).length === 1 ? 'cambio detectado' : 'cambios detectados'}</span></div><Button type="button" variant="outline" size="sm" disabled={stopping===watch.id} onClick={()=>void stop(watch.id)}>{stopping===watch.id ? 'Deteniendo…' : 'Detener'}</Button></div>)}
 </section>
}
