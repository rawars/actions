import { useEffect, useState } from 'react'
import { Activity, Check, Code2, Copy, Globe, LoaderCircle, Search } from 'lucide-react'
import { Button } from './components/ui/button'
import { Input } from './components/ui/input'
import { api } from './github'
import type { ProjectRecord } from './ProjectHub'
type Row = { name: string; count: number }
type Endpoint = Row & { errors: number; p95: number | null }
type RequestRow = { at: number; method: string; path: string; status: number; ms: number; deployment: string }
export type AnalyticsReport = {
 hours: number; limited: boolean; retention_days: number; capacity: number
 api: { requests: number; server_errors: number; client_errors: number; error_rate: number; p50: number | null; p95: number | null; endpoints: Endpoint[]; statuses: Row[]; recent: RequestRow[] }
 web: { page_count: number; views: number; sessions: number; load_p75: number | null; pages: Row[]; referrers: Row[]; devices: Row[] }
 series: { at: number; requests: number; views: number }[]
}
const count = (n: number) => n.toLocaleString('es')
const milliseconds = (n: number | null) => n === null ? '—' : `${n.toLocaleString('es', { maximumFractionDigits: n < 10 ? 2 : 1 })} ms`
const clock = (at: number) => new Date(at * 1000).toLocaleString('es', { day: '2-digit', month: 'short', hour: '2-digit', minute: '2-digit' })
const snippet = '<script defer src="/_actions/analytics.js"></script>'
export default function Analytics({ project }: { project: ProjectRecord }) {
 const [mode, setMode] = useState<'api' | 'web'>('api'), [hours, setHours] = useState('24'), [deployment, setDeployment] = useState(''), [query, setQuery] = useState(''), [live, setLive] = useState(true), [data, setData] = useState<AnalyticsReport | null>(null), [error, setError] = useState(''), [copied, setCopied] = useState(false), [retry, setRetry] = useState(0)
 useEffect(() => {
  const controller = new AbortController(); let running = false
  async function load() {
   if (running) return
   running = true
   try {
    const params = new URLSearchParams({ hours, deployment, q: query })
    const value = await api<AnalyticsReport>(`/api/projects/${project.id}/analytics?${params}`, { signal: controller.signal })
    if (!controller.signal.aborted) { setData(value); setError('') }
   } catch (e) { if (!controller.signal.aborted) setError(e instanceof Error ? e.message : 'No se pudo cargar la analítica.') }
   finally { running = false }
  }
  const debounce = setTimeout(() => void load(), 200)
  const timer = live ? setInterval(() => void load(), 5000) : undefined
  return () => { controller.abort(); clearTimeout(debounce); if (timer) clearInterval(timer) }
 }, [project.id, hours, deployment, query, live, retry])
 const published = project.deployments.find(d => d.status === 'ready')
 async function copy() { try { await navigator.clipboard.writeText(snippet); setCopied(true) } catch { setError('No se pudo copiar. Selecciona y copia el código de integración.') } }
 return <section className="analytics" aria-label="Analítica del proyecto">
  <div className="analytics-controls"><div className="analytics-modes" role="group" aria-label="Tipo de analítica"><Button size="sm" variant={mode === 'api' ? 'default' : 'ghost'} aria-pressed={mode === 'api'} onClick={() => setMode('api')}><Activity size={15}/>API / HTTP</Button><Button size="sm" variant={mode === 'web' ? 'default' : 'ghost'} aria-pressed={mode === 'web'} onClick={() => setMode('web')}><Globe size={15}/>Web</Button></div><select aria-label="Periodo de analítica" value={hours} onChange={e => setHours(e.target.value)}><option value="1">Última hora</option><option value="24">Últimas 24 horas</option><option value="168">Últimos 7 días</option></select><select aria-label="Despliegue de analítica" value={deployment} onChange={e => setDeployment(e.target.value)}><option value="">Todos los despliegues</option>{project.deployments.map(d => <option key={d.id} value={d.id}>{d.sha.slice(0, 7)}{d.status === 'ready' ? ' · Producción' : ''}</option>)}</select><Button size="sm" variant="outline" aria-pressed={live} onClick={() => setLive(v => !v)}><span className={live ? 'live-dot' : ''}/>{live ? 'En vivo' : 'En pausa'}</Button></div>
  <p className="analytics-description">{mode === 'api' ? 'Tráfico HTTP del contenedor: peticiones, estados y tiempo de respuesta. Incluye API, páginas y archivos.' : 'Uso de la aplicación en el navegador. Las páginas vistas se capturan por separado de las peticiones HTTP.'}</p>
  <div className="hub-search analytics-search"><Search size={14}/><Input aria-label="Filtrar analítica por ruta" placeholder={mode === 'api' ? 'Filtrar por endpoint…' : 'Filtrar por página…'} value={query} onChange={e => setQuery(e.target.value)}/></div>
  {error && <div className="notice" role="alert">{error}<Button variant="outline" size="sm" onClick={() => setRetry(v => v + 1)}>Reintentar</Button></div>}
  {!data ? !error && <p role="status" className="loading-line"><LoaderCircle size={16} className="spin"/>Cargando analítica…</p> : <>
   {data.limited && <p className="notice" role="status">Se alcanzó un límite de captura o almacenamiento. Las cifras muestran los eventos conservados y pueden ser parciales.</p>}
   {mode === 'web' && data.web.views === 0 && <WebSetup copied={copied} empty onCopy={() => void copy()}/>}
   <div className="analytics-overview"><dl className="analytics-stats">{(mode === 'api' ? [ ['Peticiones', count(data.api.requests)], ['Errores del servidor · 5xx', `${count(data.api.server_errors)} · ${data.api.error_rate.toLocaleString('es', {minimumFractionDigits:1,maximumFractionDigits:1})} %`], ['Latencia p50', milliseconds(data.api.p50)], ['Latencia p95', milliseconds(data.api.p95)] ] : [ ['Páginas vistas', count(data.web.views)], ['Sesiones diarias', count(data.web.sessions)], ['Carga de página p75', milliseconds(data.web.load_p75)], ['Páginas distintas', count(data.web.page_count)] ]).map(([name, value]) => <div key={name}><dt>{name}</dt><dd>{value}</dd></div>)}</dl>
   <ActivityChart data={data} mode={mode}/></div>
   {(mode === 'api' ? data.api.requests : data.web.views) === 0 && <div className="analytics-empty"><h2>{query ? 'No hay actividad con esta ruta.' : mode === 'api' ? 'Esperando las primeras peticiones.' : 'Esperando las primeras visitas.'}</h2><p>{query ? 'Cambia la búsqueda o amplía el periodo.' : mode === 'api' ? 'Las solicitudes a la dirección publicada por Actions aparecerán aquí. Las realizadas directamente al puerto del contenedor no se registran.' : 'Integra el script en tu web y abre su dirección publicada por Actions para empezar a recoger páginas vistas.'}</p>{published?.url && <a href={published.url} target="_blank" rel="noreferrer">Abrir aplicación</a>}</div>}
   {mode === 'api' ? <><div className="analytics-panels"><section className="analytics-table-panel"><h2>Endpoints</h2><div className="analytics-table-scroll"><table><thead><tr><th scope="col">Método y ruta</th><th scope="col">Peticiones</th><th scope="col">5xx</th><th scope="col">p95</th></tr></thead><tbody>{data.api.endpoints.map(row => <tr key={row.name}><th scope="row"><code>{row.name}</code></th><td>{count(row.count)}</td><td>{count(row.errors)}</td><td>{milliseconds(row.p95)}</td></tr>)}</tbody></table></div>{!data.api.endpoints.length && <p className="analytics-table-empty">Sin endpoints registrados.</p>}</section><Breakdown title="Estados HTTP" rows={data.api.statuses}/></div><section className="analytics-table-panel"><h2>Peticiones recientes</h2><div className="analytics-table-scroll"><table><thead><tr><th scope="col">Hora</th><th scope="col">Método y ruta</th><th scope="col">Estado</th><th scope="col">Tiempo</th><th scope="col">Despliegue</th></tr></thead><tbody>{data.api.recent.map((r, i) => <tr key={`${r.at}-${i}`}><td><time>{clock(r.at)}</time></td><th scope="row"><code>{r.method} {r.path}</code></th><td><span className={r.status >= 500 ? 'http-status http-failure' : 'http-status'}>{r.status}</span></td><td>{milliseconds(r.ms)}</td><td><code>{project.deployments.find(d => d.id === r.deployment)?.sha.slice(0, 7) ?? r.deployment.slice(0, 7)}</code></td></tr>)}</tbody></table></div>{!data.api.recent.length && <p className="analytics-table-empty">Sin peticiones en este periodo.</p>}</section><p className="analytics-footnote">Latencia: desde la entrada HTTP de Actions hasta recibir las cabeceras del contenedor; no incluye la descarga del cuerpo. Errores de cliente (4xx): {count(data.api.client_errors)}. Las llamadas internas entre contenedores requieren instrumentación.</p></> : <>{data.web.views > 0 && <><div className="analytics-panels"><Breakdown title="Páginas" rows={data.web.pages}/><Breakdown title="Procedencia" rows={data.web.referrers}/></div><Breakdown title="Pantallas" rows={data.web.devices}/></>}{data.web.views > 0 && <WebSetup copied={copied} empty={false} onCopy={() => void copy()}/>}<p className="analytics-footnote">Una sesión corresponde a una pestaña del navegador y se separa por día; no representa una persona única. La carga p75 usa navegaciones completas, no cambios de ruta de una SPA. Las pantallas se agrupan por ancho de ventana.</p></>}
   <p className="analytics-footnote">Producción · Datos locales · Hasta {data.retention_days} días y {count(data.capacity)} eventos por instalación · {live ? 'Actualización cada 5 s' : 'Actualización automática en pausa'}</p>
  </>}
 </section>
}
function WebSetup({ copied, empty, onCopy }: { copied: boolean; empty: boolean; onCopy: () => void }) {
 return <details className="analytics-setup" open={empty}><summary><Code2 size={16}/>Integrar analítica web</summary><p>La captura web es opcional. Añade este script al HTML de tu aplicación y vuelve a desplegar. Funciona con Vite, Astro y páginas servidas por cualquier backend; también detecta la navegación interna.</p><div className="analytics-snippet"><code>{snippet}</code><Button size="sm" variant="outline" onClick={onCopy}>{copied ? <Check size={14}/> : <Copy size={14}/>}{copied ? 'Copiado' : 'Copiar'}</Button></div><p>La ruta /_actions/analytics.js la sirve la entrada HTTP de Actions en el dominio de tu aplicación. No está dentro de tu imagen Docker. Usa la dirección publicada por Actions; el puerto directo del contenedor no sirve este script. El navegador debe permitir <code>script-src 'self'</code> y <code>connect-src 'self'</code>. No se usan cookies ni se guardan parámetros de URL. Se respetan Do Not Track y Global Privacy Control.</p></details>
}
function Breakdown({ title, rows }: { title: string; rows: Row[] }) {
 const total = rows.reduce((sum, r) => sum + r.count, 0)
 return <section className="analytics-table-panel"><h2>{title}</h2><table><thead><tr><th scope="col">{title === 'Estados HTTP' ? 'Estado' : title === 'Páginas' ? 'Ruta' : 'Origen'}</th><th scope="col">{title === 'Estados HTTP' ? 'Peticiones' : 'Vistas'}</th></tr></thead><tbody>{rows.map(r => <tr key={r.name}><th scope="row"><div className="analytics-rank"><span style={{ width: `${r.count / Math.max(total, 1) * 100}%` }}/><span>{r.name}</span></div></th><td>{count(r.count)}</td></tr>)}</tbody></table>{!rows.length && <p className="analytics-table-empty">Sin datos en este periodo.</p>}</section>
}
function ActivityChart({ data, mode }: { data: AnalyticsReport; mode: 'api' | 'web' }) {
 const rows = data.series, key = mode === 'api' ? 'requests' : 'views', max = Math.max(2, Math.ceil(Math.max(0, ...rows.map(r => r[key])) / 2) * 2), total = rows.reduce((n, r) => n + r[key], 0)
 const x = (i: number) => 10 + i / Math.max(rows.length - 1, 1) * 880
 const y = (n: number) => 152 - n / max * 140
 const points = rows.map((r, i) => `${x(i)},${y(r[key])}`).join(' ')
 return <figure className="analytics-chart"><figcaption>{mode === 'api' ? 'Peticiones' : 'Páginas vistas'} en el tiempo <span>{count(total)} en el periodo</span></figcaption>
  <div className="analytics-plot"><div className="analytics-axis-y" aria-hidden="true"><span>{count(max)}</span><span>{count(max / 2)}</span><span>0</span></div>
   <svg role="img" aria-label={`${mode === 'api' ? 'Peticiones' : 'Páginas vistas'} por intervalo: ${count(total)} en las últimas ${data.hours} horas`} viewBox="0 0 900 170" preserveAspectRatio="none"><title>Actividad por intervalo</title>{[0, .5, 1].map(n => <line key={n} x1="10" x2="890" y1={y(max * n)} y2={y(max * n)} vectorEffect="non-scaling-stroke"/>)}<polyline points={points} vectorEffect="non-scaling-stroke"/>{rows.map((r, i) => <circle key={r.at} cx={x(i)} cy={y(r[key])} r="3"><title>{clock(r.at)} · {r[key]}</title></circle>)}</svg>
   {rows.length > 0 && <div className="analytics-axis-x" aria-hidden="true"><span>{clock(rows[0].at)}</span><span>{clock(rows[rows.length - 1].at + data.hours * 3600 / 24)}</span></div>}
  </div>
 </figure>
}
