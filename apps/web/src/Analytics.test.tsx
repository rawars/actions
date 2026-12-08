import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import Analytics from './Analytics'
import type { AnalyticsReport } from './Analytics'
import type { ProjectRecord } from './ProjectHub'
const job={id:'job1',watch_id:'project1',repository:'team/demo',sha:'a'.repeat(40),status:'ready',created_at:100,updated_at:112,logs:[],url:'http://127.0.0.1:6000',container:'actions-test',options:{directory:'./',dockerfile:'Dockerfile',port:3000}}
const project:ProjectRecord={id:'project1',name:'demo',full_name:'team/demo',branch:'main',last_sha:'a'.repeat(40),last_checked_at:100,next_check_at:160,last_error:null,deployment:job.options,environment_count:0,deployments:[job]}
const report:AnalyticsReport={hours:24,limited:false,retention_days:7,capacity:50000,api:{requests:8,server_errors:1,client_errors:2,error_rate:12.5,p50:4,p95:28,endpoints:[{name:'GET /api/items',count:8,errors:1,p95:28}],statuses:[{name:'200',count:5},{name:'404',count:2},{name:'503',count:1}],recent:[{at:100,method:'GET',path:'/api/items',status:503,ms:28,deployment:'job1'}]},web:{views:3,sessions:2,load_p75:567,page_count:1,pages:[{name:'/pricing',count:3}],referrers:[{name:'search.example',count:3}],devices:[{name:'Móvil',count:3}]},series:[{at:1,requests:8,views:3}]}
const response=(data:unknown,status=200)=>Promise.resolve(new Response(JSON.stringify(data),{status,headers:{'Content-Type':'application/json'}}))
beforeEach(()=>vi.stubGlobal('fetch',vi.fn(()=>response(report))))
afterEach(()=>{cleanup();vi.unstubAllGlobals()})
it('separates real HTTP metrics from browser views without remounting the explorer',async()=>{
 const user=userEvent.setup();render(<Analytics project={project}/>);
 expect((await screen.findAllByText('GET /api/items',{selector:'code'})).length).toBe(2)
 expect(screen.getByText('12,5 %',{exact:false})).toBeInTheDocument()
 const control=screen.getByRole('combobox',{name:'Periodo de analítica'})
 await user.click(screen.getByRole('button',{name:/^Web$/}))
 expect(screen.getByText('Páginas vistas',{selector:'dt'})).toBeInTheDocument();expect(screen.getByText('/pricing')).toBeInTheDocument();expect(screen.getByText('search.example')).toBeInTheDocument()
 expect(screen.getByRole('combobox',{name:'Periodo de analítica'})).toBe(control)
 expect(screen.queryByText('Endpoints')).not.toBeInTheDocument()
 expect(vi.mocked(fetch)).toHaveBeenCalledTimes(1)
})
it('scopes the request by time, deployment and route, and pauses automatic refresh',async()=>{
 const user=userEvent.setup();render(<Analytics project={project}/>);await screen.findByText('Endpoints')
 await user.selectOptions(screen.getByRole('combobox',{name:'Periodo de analítica'}),'1')
 await user.selectOptions(screen.getByRole('combobox',{name:'Despliegue de analítica'}),'job1')
 await user.type(screen.getByRole('textbox',{name:'Filtrar analítica por ruta'}),'/api')
 await waitFor(()=>expect(vi.mocked(fetch).mock.calls.at(-1)?.[0]).toBe('/api/projects/project1/analytics?hours=1&deployment=job1&q=%2Fapi'))
 await user.click(screen.getByRole('button',{name:'En vivo'}));expect(screen.getByRole('button',{name:'En pausa'})).toHaveAttribute('aria-pressed','false')
})
it('offers an honest web integration state and no invented numbers when there are no visits',async()=>{
 vi.mocked(fetch).mockImplementation(()=>response({...report,web:{...report.web,views:0,sessions:0,page_count:0,pages:[],referrers:[],devices:[],load_p75:null}}))
 const user=userEvent.setup();render(<Analytics project={project}/>);await screen.findByText('Endpoints');await user.click(screen.getByRole('button',{name:/^Web$/}))
 expect(screen.getByText('Esperando las primeras visitas.')).toBeInTheDocument();expect(screen.getByText('<script defer src="/_actions/analytics.js"></script>')).toBeInTheDocument()
 expect(screen.getByRole('link',{name:'Abrir aplicación'})).toHaveAttribute('href',job.url)
 expect(screen.queryByText('567 ms')).not.toBeInTheDocument()
})
it('shows a recoverable API error and a partial-data warning',async()=>{
 vi.mocked(fetch).mockImplementationOnce(()=>response({error:'Conecta GitHub de nuevo.'},401))
 const user=userEvent.setup();render(<Analytics project={project}/>);expect(await screen.findByRole('alert')).toHaveTextContent('Conecta GitHub de nuevo.')
 vi.mocked(fetch).mockImplementation(()=>response({...report,limited:true}));await user.click(screen.getByRole('button',{name:'Reintentar'}))
 expect(await screen.findByRole('status')).toHaveTextContent('Se alcanzó un límite')
})
