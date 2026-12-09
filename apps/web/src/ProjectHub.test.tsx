import { BrowserRouter, useLocation } from 'react-router-dom'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import ProjectHub from './ProjectHub'
const job={id:'job1',watch_id:'project1',repository:'team/demo',sha:'a'.repeat(40),status:'ready',created_at:100,updated_at:112,logs:['RUN go test','PASS','Despliegue listo'],url:'http://127.0.0.1:6000',container:'actions-test',options:{directory:'./',dockerfile:'Dockerfile',port:3000}}
const project={id:'project1',name:'demo',full_name:'team/demo',branch:'main',last_sha:'a'.repeat(40),last_checked_at:100,next_check_at:160,last_error:null,deployment:job.options,environment_count:1,deployments:[job]}
const response=(data:unknown)=>Promise.resolve(new Response(JSON.stringify(data),{headers:{'Content-Type':'application/json'}}))
beforeEach(()=>{window.history.replaceState({},'','/');vi.stubGlobal('fetch',vi.fn((path)=>String(path).endsWith('/environment')?response({variables:[{key:'APP_TOKEN',updated_at:100}]}):response({projects:[project]})))})
afterEach(()=>{cleanup();vi.unstubAllGlobals();window.history.replaceState({},'','/')})
it('lists real projects with working detail links and search',async()=>{const user=userEvent.setup();render(<ProjectHub/>);expect(await screen.findByRole('link',{name:'demo'})).toHaveAttribute('href','/projects/project1');await user.type(screen.getByRole('textbox',{name:'Buscar proyectos'}),'missing');expect(screen.getByText('Sin resultados.')).toBeInTheDocument()})
it('renders an individual deployment with logs and runtime link',async()=>{window.history.replaceState({},'','/projects/project1/deployments/job1');render(<ProjectHub/>);expect(await screen.findByLabelText('Logs de construcción')).toHaveTextContent('RUN go test');expect(screen.getByRole('link',{name:'Abrir aplicación'})).toHaveAttribute('href',job.url);expect(screen.getAllByText('12 s').length).toBeGreaterThan(0)})
it('renders a failed deployment without a publication link',async()=>{window.history.replaceState({},'','/projects/project1/deployments/job1');vi.mocked(fetch).mockImplementation(()=>response({projects:[{...project,deployments:[{...job,status:'failed',url:null,container:null,logs:['Docker build failed']}]}]}));render(<ProjectHub/>);expect(await screen.findByRole('alert')).toHaveTextContent('El despliegue no se completó');expect(screen.getByLabelText('Logs de construcción')).toHaveTextContent('Docker build failed');expect(screen.queryByRole('link',{name:'Abrir aplicación'})).not.toBeInTheDocument()})
it('marks traces as unavailable without invented data',async()=>{window.history.replaceState({},'','/projects/project1/traces');render(<ProjectHub/>);expect(await screen.findByText('Las trazas aún no están disponibles.')).toBeInTheDocument();expect(screen.getByRole('link',{name:/Ver logs del contenedor/})).toHaveAttribute('href','/projects/project1/logs')})
it('saves a secret without returning it to the variable list',async()=>{window.history.replaceState({},'','/projects/project1/settings/environment-variables');const user=userEvent.setup();render(<ProjectHub/>);await screen.findByText('APP_TOKEN');await user.type(screen.getByLabelText('Clave'),'NEW_TOKEN');await user.type(screen.getByLabelText('Valor'),'dummy-test-secret');await user.click(screen.getByRole('button',{name:'Guardar'}));expect(await screen.findByRole('status')).toHaveTextContent('Variable guardada');expect(screen.getByLabelText('Valor')).toHaveValue('');const call=vi.mocked(fetch).mock.calls.find(([,options])=>options?.method==='POST');expect(JSON.parse(String(call?.[1]?.body))).toEqual({key:'NEW_TOKEN',value:'dummy-test-secret'})})

it('navigates between project sections without remounting the workspace or refetching everything',async()=>{
 function RoutedHub(){const{pathname}=useLocation();return <ProjectHub pathname={pathname}/>}
 const user=userEvent.setup();render(<BrowserRouter><RoutedHub/></BrowserRouter>)
 const projectLink=await screen.findByRole('link',{name:'demo'})
 const sidebar=screen.getByRole('navigation',{name:'Navegación del proyecto'})
 await user.click(projectLink)
 expect(await screen.findByText('Despliegue de producción')).toBeInTheDocument()
 await user.click(screen.getByRole('link',{name:/^Trazas$/}))
 expect(await screen.findByText('Las trazas aún no están disponibles.')).toBeInTheDocument()
 expect(screen.getByRole('navigation',{name:'Navegación del proyecto'})).toBe(sidebar)
 expect(screen.queryByText('Cargando proyectos…')).not.toBeInTheDocument()
 expect(vi.mocked(fetch)).toHaveBeenCalledTimes(1)
})

it('places images, volumes and networks directly in the project sidebar',async()=>{
 window.history.replaceState({},'','/projects/project1');render(<ProjectHub/>);await screen.findByText('Despliegue de producción')
 for(const [name,path] of [['Imágenes','images'],['Volúmenes','volumes'],['Redes','networks'],['Contenedor','settings/container']])expect(screen.getByRole('link',{name})).toHaveAttribute('href',`/projects/project1/${path}`)
 expect(screen.queryByText('Recursos Docker')).not.toBeInTheDocument()
})

it('reconnects GitHub back to the current deployment instead of creating a project',async()=>{
 const path='/projects/project1/deployments/job1?tab=logs#latest'
 window.history.replaceState({},'',path)
 vi.stubGlobal('fetch',vi.fn(()=>Promise.resolve(new Response(JSON.stringify({error:'La sesión expiró. Conecta GitHub de nuevo.'}),{status:401,headers:{'Content-Type':'application/json'}}))))
 render(<ProjectHub/>)
 expect(await screen.findByRole('link',{name:'Conectar GitHub'})).toHaveAttribute('href','/api/github/connect?return_to='+encodeURIComponent(path))
})

it('shows an authentication failure without falsely reporting that the project is missing',async()=>{
 vi.stubGlobal('fetch',vi.fn(()=>Promise.resolve(new Response(JSON.stringify({error:'La sesión expiró. Conecta GitHub de nuevo.'}),{status:401,headers:{'Content-Type':'application/json'}}))))
 window.history.replaceState({},'','/projects/project1/deployments/job1');render(<ProjectHub/>);
 expect(await screen.findByRole('alert')).toHaveTextContent('La sesión expiró')
 expect(screen.queryByText('No encontramos este proyecto.')).not.toBeInTheDocument()
})
