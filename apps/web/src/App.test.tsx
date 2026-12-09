import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import App from './App'
import GitHubSetup from './GitHubSetup'
const repository = {id:1,installation_id:12,name:'demo',full_name:'team/demo',owner:'team',private:true,default_branch:'develop',html_url:'https://github.com/team/demo',archived:false}
const ready = {configured:true,public_url:'http://localhost:5175',app_slug:'actions-demo',user:{login:'alice'}}
function respond(body: unknown, status = 200) { return Promise.resolve(new Response(JSON.stringify(body),{status,headers:{'Content-Type':'application/json'}})) }
beforeEach(() => { vi.stubGlobal('fetch',vi.fn((path: string) => path.endsWith('/status') ? respond(ready) : path.endsWith('/watches') ? respond({watches:[],changes:[],interval_seconds:300}) : respond({repositories:[repository,{...repository,id:2,name:'archived',full_name:'team/archived',archived:true}],accounts:['team'],login:'alice',install_url:'https://github.com/apps/actions-demo/installations/new'}))) })
afterEach(() => {cleanup();localStorage.clear();vi.unstubAllGlobals()})
it('selects an authorized repository and fills its production branch', async () => {
 const user = userEvent.setup();render(<App />)
 await user.click(await screen.findByRole('button',{name:/team\/demo/}))
 expect(screen.getByLabelText('Nombre del proyecto')).toHaveValue('demo')
 expect(screen.getByLabelText('Rama de producción')).toHaveValue('develop')
 expect(screen.queryByPlaceholderText('https://github.com/tu-equipo/tu-app')).not.toBeInTheDocument()
 await user.click(screen.getByRole('button',{name:'Crear proyecto'}))
 expect(await screen.findByText('Tu configuración está lista.')).toBeInTheDocument()
 expect(localStorage.getItem('actions:project-draft')).toContain('https://github.com/team/demo')
 expect(vi.mocked(fetch).mock.calls.some(([path, options]) => path === '/api/github/watches' && options?.method === 'POST' && JSON.parse(String(options.body)).branch === 'develop')).toBe(true)
})
it('filters repositories, disallows archived imports, and clears selection on disconnect', async () => {
 const user = userEvent.setup();render(<App />)
 const repo = await screen.findByRole('button',{name:/team\/demo/})
 expect(screen.getByRole('button',{name:/team\/archived/})).toBeDisabled()
 await user.click(repo)
 await user.type(screen.getByRole('textbox',{name:'Buscar repositorio'}),'missing')
 expect(screen.getByText('No encontramos repositorios con esos filtros.')).toBeInTheDocument()
 await user.click(screen.getByRole('button',{name:'Desconectar'}))
 expect(await screen.findByRole('button',{name:'Conectar GitHub'})).toBeInTheDocument()
 expect(screen.getByLabelText('Nombre del proyecto')).toHaveValue('')
})
it('shows installation setup instead of a fake repository list', async () => {
 vi.mocked(fetch).mockImplementation(() => respond({...ready,configured:false,user:null}))
 render(<App />)
 expect(await screen.findByRole('link',{name:'Configurar GitHub'})).toHaveAttribute('href','/settings/github')
 expect(screen.queryByText('team/demo')).not.toBeInTheDocument()
})
it('shows API failures and permits retry', async () => {
 vi.mocked(fetch).mockRejectedValue(new TypeError('offline'))
 const user = userEvent.setup(); render(<App />)
 expect(await screen.findByRole('alert')).toHaveTextContent('No se pudo conectar con la API')
 vi.mocked(fetch).mockImplementation(() => respond({...ready,user:null}))
 await user.click(screen.getByRole('button',{name:'Reintentar'}))
 expect(await screen.findByRole('button',{name:'Conectar GitHub'})).toBeInTheDocument()
})
it('guides the administrator and keeps the setup key out of local storage', async () => {
 vi.mocked(fetch).mockImplementation((path) => String(path).endsWith('/status') ? respond({...ready,configured:false,user:null}) : respond({error:'La clave de instalación no es válida.'},403))
 const user = userEvent.setup();render(<GitHubSetup />)
 await user.click(await screen.findByRole('button',{name:'Continuar'}))
 const secret = 'installation-key-that-is-not-a-real-secret-123'
 await user.type(screen.getByLabelText('Clave de instalación'),secret)
 await user.click(screen.getByRole('button',{name:'Registrar en GitHub'}))
 expect(await screen.findByRole('alert')).toHaveTextContent('La clave de instalación no es válida.')
 expect(localStorage.length).toBe(0)
 expect(vi.mocked(fetch).mock.calls.at(-1)?.[1]).toMatchObject({method:'POST',headers:{'X-Setup-Key':secret}})
})

it('lets an administrator choose a polling interval without configuring webhooks', async () => {
 vi.mocked(fetch).mockImplementation(() => respond({...ready,configured:false,user:null}))
 const user = userEvent.setup();render(<GitHubSetup />)
 const interval = await screen.findByLabelText('Consulta de cambios')
 expect(interval).toHaveValue('300')
 await user.selectOptions(interval,'600')
 await user.click(screen.getByRole('button',{name:'Continuar'}))
 expect(screen.getByText('Consulta cada 10 min')).toBeInTheDocument()
 expect(screen.queryByText(/Webhook/)).not.toBeInTheDocument()
})

it('allows an authenticated local admin to register GitHub without another setup key', async () => {
 vi.mocked(fetch).mockImplementation(path => String(path).endsWith('/status') ? respond({...ready,configured:false,user:null,admin_authenticated:true}) : respond({error:'Registration test reached the API'},400))
 const user=userEvent.setup();render(<GitHubSetup/>)
 await user.click(await screen.findByRole('button',{name:'Continuar'}))
 expect(screen.queryByLabelText('Clave de instalación')).not.toBeInTheDocument()
 expect(screen.getByRole('button',{name:'Registrar en GitHub'})).toBeEnabled()
 await user.click(screen.getByRole('button',{name:'Registrar en GitHub'}))
 expect(await screen.findByRole('alert')).toHaveTextContent('Registration test reached the API')
})
