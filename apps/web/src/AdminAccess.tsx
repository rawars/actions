import { useEffect, useState } from 'react'
import type { FormEvent, ReactNode } from 'react'
import { Container, LoaderCircle, LogOut } from 'lucide-react'
import { Button } from './components/ui/button'
import { Input } from './components/ui/input'
import { Label } from './components/ui/label'
import { api } from './github'
import './App.css'

type Access = { configured: boolean; authenticated: boolean; unlocked: boolean }
export default function AdminAccess({ children, navigate = (path:string)=>window.location.assign(path) }: { children: ReactNode; navigate?:(path:string)=>void }) {
 const [access,setAccess]=useState<Access|null>(null),[error,setError]=useState(''),[busy,setBusy]=useState(false),[password,setPassword]=useState(''),[confirmation,setConfirmation]=useState(''),[attempt,setAttempt]=useState(0)
 useEffect(()=>{const controller=new AbortController();api<Access>('/api/auth/status',{signal:controller.signal}).then(setAccess).catch(e=>{if(!controller.signal.aborted)setError(e.message)});return()=>controller.abort()},[attempt])
 useEffect(()=>{if(!access?.authenticated)document.title=access?.configured?'Iniciar sesión · Actions':access?.unlocked?'Configurar administrador · Actions':'Desbloquear · Actions'},[access])
 useEffect(()=>{const expired=()=>{setAccess(null);setPassword('');setConfirmation('');setError('Tu sesión terminó. Inicia sesión de nuevo.');setAttempt(v=>v+1)};window.addEventListener('actions-admin-expired',expired);return()=>window.removeEventListener('actions-admin-expired',expired)},[])
 async function submit(event:FormEvent){
  event.preventDefault();if(!access)return;setError('');
  if(access.unlocked&&!access.configured&&password!==confirmation){setError('Las contraseñas no coinciden.');return}
  setBusy(true);
  try{
   const endpoint=access.configured?'login':access.unlocked?'setup':'unlock';
   await api(`/api/auth/${endpoint}`,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(endpoint==='unlock'?{password}:{username:'admin',password})});
   const updated=await api<Access>('/api/auth/status');
   if(endpoint==='setup'){navigate('/settings/github');return}
   if(endpoint==='login'){
    const github=await api<{configured:boolean;user:{login:string}|null}>('/api/github/status');
    if(!github.configured){navigate('/settings/github');return}
    if(!github.user){
     const destination=window.location.pathname+window.location.search+window.location.hash;
     navigate('/api/github/connect?return_to='+encodeURIComponent(destination));return
    }
   }
   setPassword('');setConfirmation('');setAccess(updated);
  }catch(e){setError(e instanceof Error?e.message:'No se pudo completar el acceso.')}finally{setBusy(false)}
 }

 async function logout(){setBusy(true);setError('');try{await api('/api/auth/logout',{method:'POST'});window.location.assign('/')}catch(e){setError(e instanceof Error?e.message:'No se pudo cerrar la sesión.');setBusy(false)}}
 if(access?.authenticated)return <>{children}<div className="admin-session"><span>admin</span><Button variant="ghost" size="sm" disabled={busy} onClick={()=>void logout()}><LogOut size={14}/>Cerrar sesión</Button>{error&&<p role="alert">{error}</p>}</div></>
 const configuring=access?.unlocked&&!access.configured
 return <div className="admin-access"><a className="brand" href="/"><Container size={27}/>actions</a><main className="admin-access-main"><h1>{!access?'Conectando con Actions':access.configured?'Iniciar sesión':configuring?'Configura el administrador':'Desbloquea Actions'}</h1><p>{!access?'Comprobando el estado de esta instalación.':access.configured?'Ingresa con el administrador de esta instalación.':configuring?'Crea una contraseña propia para el usuario admin.':'Obtén la contraseña inicial desde el servidor para comenzar.'}</p>{error&&<p className="field-error" role="alert">{error}</p>}{!access?error?<Button variant="outline" onClick={()=>{setError('');setAttempt(v=>v+1)}}>Reintentar</Button>:<p role="status"><LoaderCircle size={18} className="spin"/>Conectando…</p>:<form onSubmit={event=>void submit(event)}>{(access.configured||configuring)?<div className="setup-field"><Label htmlFor="admin-username">Usuario</Label><Input id="admin-username" name="username" autoComplete="username" value="admin" readOnly/></div>:<pre className="admin-command"><code>docker compose exec actions actions-api admin initial-password</code></pre>}<div className="setup-field"><Label htmlFor="admin-password">{access.configured?'Contraseña':configuring?'Nueva contraseña':'Contraseña inicial'}</Label><Input id="admin-password" name="password" type="password" autoComplete={configuring?'new-password':access.configured?'current-password':'off'} value={password} onChange={e=>setPassword(e.target.value)} required minLength={configuring?12:1} maxLength={256}/>{configuring&&<p className="hint">Usa al menos 12 caracteres. La contraseña inicial dejará de funcionar.</p>}</div>{configuring&&<div className="setup-field"><Label htmlFor="admin-confirmation">Confirmar contraseña</Label><Input id="admin-confirmation" name="confirmation" type="password" autoComplete="new-password" value={confirmation} onChange={e=>setConfirmation(e.target.value)} required minLength={12} maxLength={256}/></div>}<Button type="submit" disabled={busy}>{busy&&<LoaderCircle size={15} className="spin"/>}{access.configured?'Ingresar':configuring?'Crear administrador':'Desbloquear'}</Button></form>}</main></div>
}
