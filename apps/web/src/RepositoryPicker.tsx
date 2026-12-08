import { AppLink } from './AppLink'
import { useEffect, useState } from 'react'
import { Check, ChevronLeft, ChevronRight, ExternalLink, GitFork, LoaderCircle, LockKeyhole, RefreshCw, Search } from 'lucide-react'
import { Button } from './components/ui/button'
import { Input } from './components/ui/input'
import { Label } from './components/ui/label'
import { api, ApiError } from './github'
import type { GitHubStatus, Repository, RepositoryResponse } from './github'

type Props = { selected: Repository | null; onSelect: (repository: Repository | null) => void; error?: string; onInterval?: (seconds: number) => void }
export default function RepositoryPicker({ selected, onSelect, error: validationError, onInterval }: Props) {
 const [status, setStatus] = useState<GitHubStatus | null>(null)
 const [data, setData] = useState<RepositoryResponse | null>(null)
 const [loading, setLoading] = useState(true)
 const [error, setError] = useState('')
 const [retry, setRetry] = useState(0)
 const [query, setQuery] = useState('')
 const [account, setAccount] = useState('')
 const [page, setPage] = useState(0)
 const [disconnecting, setDisconnecting] = useState(false)
 const callbackError = new URLSearchParams(window.location.search).get('github_error')
 useEffect(() => {
  const controller = new AbortController()
  async function load() {
   try {
    const current = await api<GitHubStatus>('/api/github/status', {signal:controller.signal})
    if (controller.signal.aborted) return
    setStatus(current); onInterval?.(current.detection?.interval_seconds ?? 300)
    if (current.user) {
     const repos = await api<RepositoryResponse>('/api/github/repositories', {signal:controller.signal})
     if (!controller.signal.aborted) setData(repos)
    }
   } catch(e) {
    if (controller.signal.aborted) return
    setError(e instanceof Error ? e.message : 'No se pudieron cargar los repositorios.')
    if (e instanceof ApiError && e.status === 401) setStatus(s => s ? {...s, user:null} : s)
   } finally { if (!controller.signal.aborted) setLoading(false) }
  }
  void load(); return () => controller.abort()
 },[retry, onInterval])
 // A refreshed authorization list is authoritative; never retain a removed or inaccessible selection.
 useEffect(() => { if (!loading && selected && (!data || !data.repositories.some(r => r.id === selected.id && !r.archived))) onSelect(null) },[data, loading, selected, onSelect])
 function reload() { setLoading(true); setError(''); setData(null); setRetry(r => r + 1) }
 const repositories = (data?.repositories ?? []).filter(r => (!account || r.owner === account) && r.full_name.toLowerCase().includes(query.toLowerCase()))
 const pages = Math.max(1,Math.ceil(repositories.length / 6))
 const activePage = Math.min(page,pages-1)
 async function disconnect() {
  setDisconnecting(true); setError('')
  try { await api('/api/github/disconnect', {method:'POST'}); onSelect(null); setData(null); setStatus(s => s ? {...s,user:null}:s) }
  catch(e) {setError(e instanceof Error ? e.message : 'No se pudo desconectar.')}
  finally {setDisconnecting(false)}
 }
 return <section className="form-section repository-section" id="repository" tabIndex={-1} aria-labelledby="repository-heading">
  <div className="section-heading"><h2 id="repository-heading">Importa tu repositorio</h2><span className="subtle-tag">GitHub</span></div>
  {callbackError && <p role="alert" className="notice">{callbackError === 'setup' ? 'No se pudo completar el registro. Reinicia el asistente; si ya creaste la App, revisa su registro antes de volver a intentarlo.' : 'La conexión fue cancelada o caducó. Vuelve a conectar tu cuenta.'}</p>}
  {loading ? <p role="status" className="loading-line"><LoaderCircle size={16} className="spin"/> {status?.user ? 'Cargando repositorios…' : 'Comprobando conexión…'}</p> : !status ? <p className="section-description">No se pudo comprobar la conexión con GitHub.</p> : !status.configured ? <div className="connection-empty"><GitFork size={28}/><h3>Configura GitHub para empezar</h3><p>El administrador debe registrar la integración de esta instalación. Solo se hace una vez.</p><Button asChild variant="outline"><AppLink href="/settings/github">Configurar GitHub <ChevronRight size={15}/></AppLink></Button></div> : !status.user ? <div className="connection-empty"><GitFork size={28}/><h3>Tu próximo proyecto está en GitHub.</h3><p>Conecta tu cuenta y elige los repositorios a los que Actions podrá acceder.</p><Button type="button" onClick={() => window.location.assign('/api/github/connect?return_to=' + encodeURIComponent(window.location.pathname + window.location.search + window.location.hash))}><GitFork size={16}/> Conectar GitHub</Button></div> : <>
   <div className="connected-account"><span><span className="connection-check"><Check size={12}/></span>Conectado como <strong>{status.user.login}</strong></span><Button type="button" variant="ghost" size="sm" disabled={disconnecting} onClick={disconnect}>{disconnecting ? 'Desconectando…' : 'Desconectar'}</Button></div>
   {data && <><div className="repository-tools"><div><Label className="sr-only" htmlFor="git-account">Cuenta u organización</Label><select id="git-account" value={account} onChange={e => {setAccount(e.target.value);setPage(0)}}><option value="">Todas las cuentas</option>{data.accounts.map(a => <option key={a} value={a}>{a}</option>)}</select></div><div className="repo-search"><Search size={14}/><Label htmlFor="repo-search" className="sr-only">Buscar repositorio</Label><Input id="repo-search" placeholder="Buscar repositorio…" value={query} onChange={e => {setQuery(e.target.value);setPage(0)}}/></div></div>
   <div className="repo-list" id="repository-list" tabIndex={-1} aria-label="Repositorios autorizados" aria-describedby={validationError ? 'repository-error' : undefined}>
    {repositories.length === 0 ? <div className="repo-empty"><p>{data.repositories.length === 0 ? 'Todavía no hay repositorios autorizados.' : 'No encontramos repositorios con esos filtros.'}</p><span>{data.repositories.length === 0 ? 'Instala la App en tu cuenta y elige los repositorios que quieres importar.' : 'Prueba con otro nombre o selecciona todas las cuentas.'}</span></div> : repositories.slice(activePage*6,activePage*6+6).map(repo => <button key={repo.id} type="button" className={`repo-item ${selected?.id === repo.id ? 'selected' : ''}`} disabled={repo.archived} aria-pressed={selected?.id === repo.id} onClick={() => onSelect(repo)}><GitFork size={17}/><span className="repo-item-copy"><strong>{repo.full_name}</strong><span>{repo.archived ? 'Archivado' : repo.default_branch}</span></span>{repo.private && <span className="private-label"><LockKeyhole size={12}/>Privado</span>}<span className="repo-choice">{selected?.id === repo.id ? <><Check size={14}/>Seleccionado</> : 'Importar'}</span></button>)}
   </div>
   {pages > 1 && <div className="repo-pagination"><span>{activePage+1} de {pages}</span><Button type="button" variant="ghost" size="icon" aria-label="Página anterior" disabled={activePage === 0} onClick={() => setPage(p => p-1)}><ChevronLeft size={15}/></Button><Button type="button" variant="ghost" size="icon" aria-label="Página siguiente" disabled={activePage === pages-1} onClick={() => setPage(p => p+1)}><ChevronRight size={15}/></Button></div>}
   <div className="repository-bottom"><AppLink href={data.install_url}>Gestionar acceso a repositorios <ExternalLink size={12}/></AppLink><Button type="button" variant="ghost" size="sm" onClick={reload}><RefreshCw size={13}/>Actualizar</Button></div></>}
  </>}
  {error && <div className="api-error" role="alert"><p>{error}</p><Button type="button" variant="outline" size="sm" onClick={reload}>Reintentar</Button></div>}
  {validationError && <p className="field-error" id="repository-error" role="alert">Selecciona un repositorio para continuar.</p>}
 </section>
}
