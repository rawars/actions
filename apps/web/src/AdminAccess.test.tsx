import { afterEach, expect, it, vi } from 'vitest'
import { act, cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import AdminAccess from './AdminAccess'
const respond=(value:unknown,status=200)=>Promise.resolve(new Response(JSON.stringify(value),{status,headers:{'Content-Type':'application/json'}}))
afterEach(()=>{cleanup();vi.unstubAllGlobals()})
it('unlocks before allowing admin creation and does not store passwords in the browser',async()=>{
 let unlocked=false
 const fetcher=vi.fn((path:RequestInfo|URL)=>String(path).endsWith('/status')?respond({configured:false,authenticated:false,unlocked}):((unlocked=true),respond({ok:true})))
 vi.stubGlobal('fetch',fetcher)
 const user=userEvent.setup();render(<AdminAccess><p>Application</p></AdminAccess>)
 expect(await screen.findByRole('heading',{name:'Desbloquea Actions'})).toBeInTheDocument()
 expect(screen.queryByText('Application')).not.toBeInTheDocument()
 await user.type(screen.getByLabelText('Contraseña inicial'),'disposable-bootstrap-key')
 await user.click(screen.getByRole('button',{name:'Desbloquear'}))
 expect(await screen.findByRole('heading',{name:'Configura el administrador'})).toBeInTheDocument()
 expect(screen.getByLabelText('Usuario')).toHaveValue('admin')
 expect(screen.getByLabelText('Nueva contraseña')).toHaveValue('')
 await user.type(screen.getByLabelText('Nueva contraseña'),'a-long-test-password')
 await user.type(screen.getByLabelText('Confirmar contraseña'),'another-test-password')
 await user.click(screen.getByRole('button',{name:'Crear administrador'}))
 expect(await screen.findByRole('alert')).toHaveTextContent('Las contraseñas no coinciden')
 expect(localStorage.length).toBe(0)
 expect(fetcher.mock.calls.filter(([path])=>String(path).endsWith('/setup'))).toHaveLength(0)
})
it('shows login failures and keeps the application hidden',async()=>{
 vi.stubGlobal('fetch',vi.fn((path:RequestInfo|URL)=>String(path).endsWith('/status')?respond({configured:true,authenticated:false,unlocked:false}):respond({error:'Usuario o contraseña incorrectos.'},401)))
 const user=userEvent.setup();render(<AdminAccess><p>Application</p></AdminAccess>)
 await user.type(await screen.findByLabelText('Contraseña'),'incorrect-password')
 await user.click(screen.getByRole('button',{name:'Ingresar'}))
 expect(await screen.findByRole('alert')).toHaveTextContent('Usuario o contraseña incorrectos.')
 expect(screen.queryByText('Application')).not.toBeInTheDocument()
})
it('renders the application only after server authentication and handles expired sessions',async()=>{
 const fetcher=vi.fn(()=>respond({configured:true,authenticated:true,unlocked:false}));vi.stubGlobal('fetch',fetcher)
 render(<AdminAccess><p>Application</p></AdminAccess>)
 expect(await screen.findByText('Application')).toBeInTheDocument()
 expect(screen.getByRole('button',{name:'Cerrar sesión'})).toBeInTheDocument()
 fetcher.mockImplementation(()=>respond({configured:true,authenticated:false,unlocked:false}))
 await act(async()=>{window.dispatchEvent(new Event('actions-admin-expired'))})
 expect(await screen.findByRole('heading',{name:'Iniciar sesión'})).toBeInTheDocument()
 expect(screen.queryByText('Application')).not.toBeInTheDocument()
})

it('renews missing GitHub authentication before mounting the project and preserves the requested route',async()=>{
 let loggedIn=false
 vi.stubGlobal('fetch',vi.fn((path:RequestInfo|URL)=>{
  if(String(path)==='/api/auth/login'){loggedIn=true;return respond({ok:true})}
  if(String(path)==='/api/github/status')return respond({configured:true,user:null})
  return respond({configured:true,authenticated:loggedIn,unlocked:false})
 }))
 window.history.replaceState({},'','/projects/p/deployments/job?view=logs#build')
 const navigate=vi.fn(),user=userEvent.setup();render(<AdminAccess navigate={navigate}><p>Application</p></AdminAccess>)
 await user.type(await screen.findByLabelText('Contraseña'),'disposable-password');await user.click(screen.getByRole('button',{name:'Ingresar'}))
 expect(navigate).toHaveBeenCalledWith('/api/github/connect?return_to='+encodeURIComponent('/projects/p/deployments/job?view=logs#build'))
 expect(screen.queryByText('Application')).not.toBeInTheDocument();window.history.replaceState({},'','/')
})
it('opens the requested application after login when GitHub authentication is still valid',async()=>{
 let loggedIn=false
 vi.stubGlobal('fetch',vi.fn((path:RequestInfo|URL)=>{
  if(String(path)==='/api/auth/login'){loggedIn=true;return respond({ok:true})}
  if(String(path)==='/api/github/status')return respond({configured:true,user:{login:'rawars'}})
  return respond({configured:true,authenticated:loggedIn,unlocked:false})
 }))
 const navigate=vi.fn(),user=userEvent.setup();render(<AdminAccess navigate={navigate}><p>Application</p></AdminAccess>)
 await user.type(await screen.findByLabelText('Contraseña'),'disposable-password');await user.click(screen.getByRole('button',{name:'Ingresar'}))
 expect(await screen.findByText('Application')).toBeInTheDocument();expect(navigate).not.toHaveBeenCalled()
})
