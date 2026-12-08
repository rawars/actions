import { AppLink } from './AppLink'
import { useCallback, useState } from 'react'
import type { FormEvent, ReactNode } from 'react'
import { ArrowLeft, ArrowRight, Check, ChevronDown, ChevronRight, Container, ExternalLink, FileCode2, GitBranch, GitFork, LoaderCircle, Plus, Trash2 } from 'lucide-react'
import { Button } from './components/ui/button'
import { Input } from './components/ui/input'
import { Label } from './components/ui/label'
import { Switch } from './components/ui/switch'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from './components/ui/collapsible'
import { projectSchema, saveDraft, validateVariables } from './project'
import type { EnvironmentVariable, Project } from './project'
import RepositoryPicker from './RepositoryPicker'
import { api, ApiError } from './github'
import MonitoringStatus from './MonitoringStatus'
import type { Repository } from './github'
import './App.css'

function Field({ id, title, hint, error, children }: { id: string; title: string; hint?: string; error?: string; children: ReactNode }) {
 return <div className="field"><Label htmlFor={id}>{title}</Label>{children}{error ? <p className="field-error" id={`${id}-error`}>{error}</p> : hint && <p className="hint" id={`${id}-hint`}>{hint}</p>}</div>
}
function App() {
 const [values, setValues] = useState({ repository: '', name: '', branch: 'main', directory: './', dockerfile: 'Dockerfile', port: '3000', automatic: true })
 const [errors, setErrors] = useState<Record<string,string>>({})
 const [selected, setSelected] = useState<Repository | null>(null)
 const onSelect = useCallback((repo: Repository | null) => {
  setSelected(repo); setValues(v => ({...v, repository: repo?.html_url ?? '', name: repo ? repo.name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '').slice(0,63).replace(/-$/, '') : '', branch: repo?.default_branch ?? 'main'})); setErrors(e => ({...e, repository:''}))
 }, [])
 const [variables, setVariables] = useState<EnvironmentVariable[]>([])
 const [variableError, setVariableError] = useState('')
 const [advanced, setAdvanced] = useState(false)
 const [environment, setEnvironment] = useState(false)
 const [intervalSeconds, setIntervalSeconds] = useState(300)
 const [deployDocker, setDeployDocker] = useState(false)
 const [watchCreated, setWatchCreated] = useState(false)
 const [saving, setSaving] = useState(false)
 const [saved, setSaved] = useState<Project | null>(null)
 const [storageError, setStorageError] = useState('')
 const set = (key: string, value: string | boolean) => { setValues(v => ({ ...v, [key]: value })); setErrors(e => ({ ...e, [key]: '' })) }
 const input = (key: keyof Omit<typeof values, 'automatic'>, placeholder?: string) => <Input id={key} value={values[key]} placeholder={placeholder} onChange={e => set(key, e.target.value)} aria-invalid={!!errors[key]} aria-describedby={errors[key] ? `${key}-error` : undefined} autoComplete="off" spellCheck={false} />
 async function submit(e: FormEvent) {
  e.preventDefault(); setStorageError('')
  const result = projectSchema.safeParse({...values, github: selected ? {repositoryId:selected.id, installationId:selected.installation_id} : undefined})
  const envError = deployDocker && variables.some(v=>v.key||v.value) ? 'Configura las variables en la sección Variables de entorno del proyecto después de crearlo. Elimina estas filas para continuar.' : validateVariables(variables); setVariableError(envError)
  if (!result.success || envError) {
   const next: Record<string,string> = {}
   if (!result.success) result.error.issues.forEach(i => { const key = String(i.path[0]); next[key] ??= i.message })
   setErrors(next)
   if (next.directory || next.dockerfile || next.port) setAdvanced(true)
   if (envError) setEnvironment(true)
   requestAnimationFrame(() => document.getElementById(Object.keys(next)[0] ?? 'env-key-0')?.focus())
   return
  }
  setSaving(true)
  let monitoringStarted = false
  try {
   if (values.automatic && selected) {
    await api('/api/github/watches', { method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({repository_id:selected.id,installation_id:selected.installation_id,branch:result.data.branch,name:result.data.name,deployment:deployDocker?{directory:result.data.directory,dockerfile:result.data.dockerfile,port:result.data.port}:null}) })
    monitoringStarted = true
   }
   saveDraft(result.data); setWatchCreated(monitoringStarted); setSaved(result.data); setVariables([]); requestAnimationFrame(() => document.getElementById('saved-title')?.focus())
  }
  catch (error) { setStorageError(error instanceof ApiError ? error.message : monitoringStarted ? 'La consulta periódica está activada, pero no se pudo guardar el borrador local. Puedes volver a intentarlo.' : 'No se pudo guardar el borrador en este navegador. Comprueba el almacenamiento local y vuelve a intentarlo.') }
  finally { setSaving(false) }
 }
 return <div className="app-shell">
  <header className="workspace-header"><AppLink className="brand" href="/" aria-label="Actions, inicio"><span className="brand-mark"><Container size={19} /></span>actions</AppLink><AppLink href="/deployments" className="header-link">Despliegues</AppLink></header>
  <div className="breadcrumb"><span>Proyectos</span><ChevronRight size={14}/><span>Nuevo proyecto</span></div>
  <main>
   <div className="page-title"><h1>Crea tu proyecto.</h1><p>Del repositorio a tu próximo despliegue.</p></div>
   <div className="project-layout">
    <aside className="source-panel"><div className="source-icon"><GitFork size={26}/></div><h2>Todo empieza con tu código.</h2><p>Conecta un repositorio y define cómo se ejecutará tu contenedor.</p><div className="source-details"><span><GitBranch size={15}/> Tu código, en tu repositorio</span><span><FileCode2 size={15}/> Construcción con Dockerfile</span><span><Container size={15}/> Un proyecto por aplicación</span></div><div className="source-note"><strong>Tu integración, tu infraestructura.</strong><p>Configura GitHub una vez para que cada usuario conecte su cuenta.</p><AppLink href="/settings/github">Configurar integración <ArrowRight size={14}/></AppLink></div></aside>
    <div className="form-column">
     {saved ? <section className="success-panel" aria-labelledby="saved-title"><div className="success-icon"><Check size={24}/></div><h2 id="saved-title" tabIndex={-1}>Tu configuración está lista.</h2><p>Guardamos <strong>{saved.name}</strong> como borrador en este navegador.</p><dl><div><dt>Repositorio</dt><dd>{saved.repository.replace('https://', '')}</dd></div><div><dt>Rama</dt><dd>{saved.branch}</dd></div><div><dt>Contenedor</dt><dd>{saved.dockerfile} · puerto {saved.port}</dd></div></dl><div className="notice">La configuración del proyecto se guardó en este navegador. Las variables de entorno no se guardaron.{watchCreated && <span> La consulta periódica de esta rama está activada.{deployDocker ? ' El siguiente commit iniciará un despliegue Docker.' : ''}</span>}</div><Button asChild className="deployment-link"><AppLink href="/deployments">Ver despliegues y logs <ArrowRight size={15}/></AppLink></Button><MonitoringStatus/><Button onClick={() => setSaved(null)} variant="outline"><ArrowLeft size={15}/> Volver a la configuración</Button></section> : <form onSubmit={submit} noValidate>
      <RepositoryPicker selected={selected} onSelect={onSelect} error={errors.repository} onInterval={setIntervalSeconds}/>
      <section className="form-section"><h2>Configura el proyecto</h2><div className="two-fields"><Field id="name" title="Nombre del proyecto" hint="Minúsculas, números y guiones." error={errors.name}>{input('name', 'mi-proyecto')}</Field><Field id="branch" title="Rama de producción" error={errors.branch}><div className="icon-input"><GitBranch size={15}/>{input('branch')}</div></Field></div><div className="automatic"><div><Label htmlFor="automatic">Detectar cambios automáticamente</Label><p className="hint">Consulta cada {intervalSeconds / 60} min. Cada nuevo commit se registra y, si activas Docker, se despliega automáticamente.</p></div><Switch id="automatic" checked={values.automatic} onCheckedChange={v => set('automatic', v)}/></div></section>
      <Collapsible open={advanced} onOpenChange={setAdvanced} className="disclosure"><CollapsibleTrigger className="disclosure-trigger"><span><Container size={17}/> Construcción y contenedor</span><ChevronDown size={16} className={advanced ? 'rotated' : ''}/></CollapsibleTrigger><CollapsibleContent><div className="disclosure-body"><div className="automatic docker-enable"><div><Label htmlFor="deploy-docker">Construir y desplegar en Docker</Label><p className="hint">Publica en un puerto local del servidor al detectar un nuevo commit.</p></div><Switch id="deploy-docker" checked={deployDocker} disabled={!values.automatic} onCheckedChange={setDeployDocker}/></div><Field id="directory" title="Directorio raíz" hint="Ruta relativa a la raíz del repositorio." error={errors.directory}>{input('directory')}</Field><div className="two-fields"><Field id="dockerfile" title="Ruta del Dockerfile" error={errors.dockerfile}>{input('dockerfile')}</Field><Field id="port" title="Puerto del contenedor" error={errors.port}><Input id="port" inputMode="numeric" value={values.port} onChange={e => set('port', e.target.value)} aria-invalid={!!errors.port} aria-describedby={errors.port ? 'port-error' : undefined}/></Field></div><p className="hint">Tu aplicación debe escuchar en 0.0.0.0 y en el puerto indicado.</p></div></CollapsibleContent></Collapsible>
      <Collapsible open={environment} onOpenChange={setEnvironment} className="disclosure"><CollapsibleTrigger className="disclosure-trigger"><span><FileCode2 size={17}/> Variables de entorno {variables.length > 0 && <span className="count">{variables.length}</span>}</span><ChevronDown size={16} className={environment ? 'rotated' : ''}/></CollapsibleTrigger><CollapsibleContent><div className="disclosure-body"><p className="hint env-note">Las variables de producción se configuran y guardan en la sección Variables de entorno del proyecto después de crearlo. Estas filas solo sirven como borrador y no se guardan.</p>{variables.map((row, index) => <div className="env-row" key={row.id}><div><Label htmlFor={`env-key-${index}`} className="sr-only">Clave {index + 1}</Label><Input id={`env-key-${index}`} placeholder="VARIABLE" value={row.key} onChange={e => setVariables(v => v.map(item => item.id === row.id ? {...item, key: e.target.value} : item))} spellCheck={false}/></div><div><Label htmlFor={`env-value-${index}`} className="sr-only">Valor {index + 1}</Label><Input id={`env-value-${index}`} type="password" placeholder="Valor" value={row.value} autoComplete="new-password" onChange={e => setVariables(v => v.map(item => item.id === row.id ? {...item, value: e.target.value} : item))}/></div><Button type="button" variant="ghost" size="icon" aria-label={`Eliminar variable ${index + 1}`} onClick={() => setVariables(v => v.filter(item => item.id !== row.id))}><Trash2 size={16}/></Button></div>)}{variableError && <p className="field-error" role="alert">{variableError}</p>}<Button type="button" variant="outline" size="sm" onClick={() => setVariables(v => [...v, {id: crypto.randomUUID(), key: '', value: ''}])}><Plus size={15}/> Añadir variable</Button></div></CollapsibleContent></Collapsible>
      <div className="form-footer"><div className="draft-note"><span className="status-dot"/>Borrador local · {values.automatic ? 'supervisión en servidor' : 'sin supervisión'}</div>{storageError && <p role="alert" className="field-error">{storageError}</p>}<Button className="submit-button" type="submit" disabled={saving}>{saving ? <LoaderCircle size={16} className="spin"/> : <Plus size={16}/>} {saving ? 'Guardando…' : 'Crear proyecto'}{!saving && <ArrowRight size={16}/>}</Button><p>Se guardará un borrador{values.automatic ? ' y se activará la consulta periódica' : ' local'}{deployDocker ? '. El próximo commit iniciará el despliegue Docker.' : '. Docker está desactivado para este proyecto.'}</p></div>
     </form>}
    </div>
   </div>
   <footer className="page-footer"><span>El código es tuyo. El siguiente paso, también.</span><AppLink href="https://docs.docker.com/reference/dockerfile/" target="_blank" rel="noreferrer">Referencia de Dockerfile <ExternalLink size={12}/></AppLink></footer>
  </main>
 </div>
}
export default App
