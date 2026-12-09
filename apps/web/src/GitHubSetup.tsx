import { AppLink } from './AppLink'
import { useEffect, useRef, useState } from 'react'
import type { FormEvent } from 'react'
import { ArrowLeft, ArrowRight, Check, Container, ExternalLink, GitFork, LoaderCircle } from 'lucide-react'
import { Button } from './components/ui/button'
import { Input } from './components/ui/input'
import { Label } from './components/ui/label'
import { api } from './github'
import type { GitHubStatus } from './github'

export default function GitHubSetup() {
 const [status, setStatus] = useState<GitHubStatus | null>(null)
 const [error, setError] = useState('')
 const [name, setName] = useState('Actions')
 const [organization, setOrganization] = useState('')
 const [intervalSeconds, setIntervalSeconds] = useState(300)
 const [key, setKey] = useState('')
 const [step, setStep] = useState(1)
 const [busy, setBusy] = useState(false)
 const [attempt, setAttempt] = useState(0)
 const [registration, setRegistration] = useState<{ action: string; manifest: unknown } | null>(null)
 const registrationForm = useRef<HTMLFormElement>(null)
 useEffect(() => {
  const controller = new AbortController()
  api<GitHubStatus>('/api/github/status', { signal: controller.signal }).then(setStatus).catch(e => { if (!controller.signal.aborted) setError(e.message) })
  return () => controller.abort()
 }, [attempt])
 useEffect(() => { if (registration) registrationForm.current?.submit() }, [registration])
 async function register(event: FormEvent) {
  event.preventDefault(); if (step === 1) { setStep(2); return } setBusy(true); setError('')
  try {
   const result = await api<{ action: string; manifest: unknown }>('/api/github/setup', { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Setup-Key': key }, body: JSON.stringify({ name, organization, detection: { interval_seconds: intervalSeconds } }) })
   // Only post the non-secret manifest to the fixed GitHub registration destination.
   const destination = new URL(result.action)
   if (destination.origin !== 'https://github.com') throw new Error('La dirección de registro no es válida.')
   setKey(''); setRegistration(result)
  } catch(e) { setError(e instanceof Error ? e.message : 'No se pudo iniciar el registro.'); setBusy(false) }
 }
 return <div className="app-shell"><header className="workspace-header"><AppLink className="brand" href="/"><span className="brand-mark"><Container size={19}/></span>actions</AppLink><span className="subtle-tag">Configuración de la instalación</span></header>
  <main className="setup-main"><AppLink href="/" className="back-link"><ArrowLeft size={14}/> Volver al proyecto</AppLink><div className="page-title"><h1>GitHub, en tu infraestructura.</h1><p>Una integración propia para todos los usuarios de esta instalación.</p></div>
  <div className="setup-layout"><aside className="setup-sidebar"><ol className="setup-steps"><li className={step === 1 ? 'current' : ''}><span>{step > 1 ? <Check size={14}/> : '1'}</span>Datos de la instalación</li><li className={step === 2 ? 'current' : ''}><span>2</span>Registrar en GitHub</li><li><span>3</span>Conectar tu cuenta</li></ol><p className="hint">Solo el administrador realiza esta configuración. Después, cada usuario elige los repositorios que desea compartir.</p></aside>
   <section className="form-column setup-card">
   {!status ? <div className="setup-body">{error ? <><p role="alert" className="field-error">{error}</p><Button variant="outline" onClick={() => {setError(''); setAttempt(a => a + 1)}}>Reintentar</Button></> : <p role="status" className="loading-line"><LoaderCircle className="spin" size={16}/> Comprobando instalación…</p>}</div> : status.configured ? <div className="setup-body"><div className="success-icon"><Check size={22}/></div><h2>GitHub está configurado.</h2><p className="section-description">Esta instalación utiliza la App <strong>{status.app_slug}</strong>. Consulta cambios cada {(status.detection?.interval_seconds ?? 300) / 60} minutos. Ya puedes conectar tu cuenta y elegir un repositorio.</p><Button asChild><AppLink href="/new">Seleccionar repositorio <ArrowRight size={15}/></AppLink></Button></div> : <form onSubmit={register}><div className="setup-body">
   {step === 1 ? <><h2>Prepara tu integración</h2><p className="section-description">El servidor define la dirección a la que GitHub te devolverá después del registro.</p><div className="setup-field"><Label htmlFor="public-url">Dirección de Actions</Label><Input id="public-url" value={status.public_url} readOnly/><p className="hint">Para cambiarla, configura ACTIONS_PUBLIC_URL en el servidor.</p></div><div className="setup-field"><Label htmlFor="app-name">Nombre de la GitHub App</Label><Input id="app-name" value={name} onChange={e => setName(e.target.value)} minLength={3} maxLength={80} required/><p className="hint">Debe ser único en GitHub. Puedes ajustarlo durante el registro.</p></div><div className="setup-field"><Label htmlFor="organization">Organización propietaria <span className="optional">Opcional</span></Label><Input id="organization" placeholder="mi-organizacion" value={organization} onChange={e => setOrganization(e.target.value)} pattern="[A-Za-z0-9-]+" maxLength={39}/><p className="hint">Déjalo vacío para registrar la App en tu cuenta personal.</p></div><div className="setup-field"><Label htmlFor="poll-interval">Consulta de cambios</Label><select id="poll-interval" value={intervalSeconds} onChange={e => setIntervalSeconds(Number(e.target.value))}>{[1,5,10,15,30,60].map(minutes => <option key={minutes} value={minutes*60}>Cada {minutes} {minutes === 1 ? 'minuto' : 'minutos'}</option>)}</select><p className="hint">Actions consultará GitHub desde tu servidor. No necesitas una dirección pública; solo conexión saliente a internet.</p></div><Button type="button" onClick={() => { if (name.trim().length < 3) { setError('Escribe un nombre de al menos 3 caracteres.'); return } if (organization && !/^[A-Za-z0-9-]{1,39}$/.test(organization)) { setError('Introduce el identificador de la organización.'); return } setError(''); setStep(2) }}>Continuar <ArrowRight size={15}/></Button></> : <><h2>Registra tu GitHub App</h2><p className="section-description">Prepararemos el registro de <strong>{name}</strong>{organization ? ` en ${organization}` : ' en tu cuenta'}. GitHub te pedirá confirmar la creación.</p><dl className="permission-summary"><div><dt>Acceso solicitado</dt><dd>Lectura del contenido y metadatos</dd></div><div><dt>Repositorios</dt><dd>Los que cada usuario autorice</dd></div><div><dt>Detección</dt><dd>Consulta cada {intervalSeconds / 60} min</dd></div><div><dt>Marketplace</dt><dd>No se publicará</dd></div></dl>{!status.admin_authenticated&&<div className="setup-field"><Label htmlFor="setup-key">Clave de instalación</Label><Input id="setup-key" type="password" value={key} onChange={e => setKey(e.target.value)} autoComplete="off" required minLength={32}/><p className="hint">El administrador la encontrará en el archivo setup-key del directorio de datos del servidor.</p></div>}<p className="notice">Las credenciales se reciben y guardan en tu servidor. Los usuarios no necesitan verlas ni copiarlas.</p><div className="setup-actions"><Button type="button" variant="outline" disabled={busy} onClick={() => {setStep(1);setError('')}}><ArrowLeft size={14}/> Atrás</Button><Button type="submit" disabled={busy || (!status.admin_authenticated && key.length < 32)}>{busy ? <LoaderCircle size={15} className="spin"/> : <GitFork size={15}/>} {busy ? 'Abriendo GitHub…' : 'Registrar en GitHub'}<ExternalLink size={14}/></Button></div></>}
   {error && <p className="field-error setup-error" role="alert">{error}</p>}
   </div></form>}
   </section></div>
   {registration && <form ref={registrationForm} action={registration.action} method="post" hidden><input type="hidden" name="manifest" value={JSON.stringify(registration.manifest)}/></form>}
  </main></div>
}
