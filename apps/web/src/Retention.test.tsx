import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import Retention from './Retention'
const policy={enabled:false,keep_deployments:20,keep_successful:5,deployment_days:30,log_days:7}
const preview={policy,last_run:null,plan:{delete:['old'],clear_logs:[],protected:['live'],blocked:false}}
const response=(value:unknown,status=200)=>Promise.resolve(new Response(JSON.stringify(value),{status,headers:{'Content-Type':'application/json'}}))
afterEach(()=>{cleanup();vi.unstubAllGlobals()})
it('shows a preview and requires explicit confirmation before cleanup',async()=>{
 const fetcher=vi.fn(()=>response(preview));vi.stubGlobal('fetch',fetcher)
 const user=userEvent.setup();render(<Retention project={{id:'project'}}/>);
 expect(await screen.findByText(/1 despliegues candidatos/)).toBeInTheDocument()
 await user.click(screen.getByRole('button',{name:'Limpiar ahora'}))
 expect(screen.getByRole('dialog',{name:'Limpiar recursos antiguos'})).toBeInTheDocument()
 expect(fetcher.mock.calls).toHaveLength(1)
 await user.click(screen.getByRole('button',{name:'Cancelar'}))
 expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
})
it('requires saving changes before cleanup and reports server failures',async()=>{
 const fetcher=vi.fn((_:RequestInfo|URL,options?:RequestInit)=>options?.method==='POST'?response({error:'Política inválida'},400):response(preview));vi.stubGlobal('fetch',fetcher)
 const user=userEvent.setup();render(<Retention project={{id:'project'}}/>);
 const count=await screen.findByLabelText('Despliegues conservados');await user.clear(count);await user.type(count,'30')
 expect(screen.queryByRole('button',{name:'Limpiar ahora'})).not.toBeInTheDocument()
 await user.click(screen.getByRole('button',{name:'Guardar política'}))
 expect(await screen.findByRole('alert')).toHaveTextContent('Política inválida')
 expect(fetcher.mock.calls.at(-1)?.[1]?.body).toContain('"keep_deployments":30')
})
it('blocks cleanup while a deployment is active',async()=>{
 vi.stubGlobal('fetch',vi.fn(()=>response({...preview,plan:{...preview.plan,blocked:true}})))
 render(<Retention project={{id:'project'}}/>);expect(await screen.findByRole('button',{name:'Limpiar ahora'})).toBeDisabled()
})
it('refreshes the persisted cleanup report after confirmation',async()=>{
 let cleaned=false
 const fetcher=vi.fn((path:RequestInfo|URL)=>{if(String(path).endsWith('/cleanup')){cleaned=true;return response({ok:true})}return response(cleaned?{...preview,last_run:{at:100,deleted:['old'],logs_cleared:[],images_removed:1,skipped:['abc: Imagen utilizada; conservada']},plan:{...preview.plan,delete:[]}}:preview)});vi.stubGlobal('fetch',fetcher)
 const user=userEvent.setup();render(<Retention project={{id:'project'}}/>);await user.click(await screen.findByRole('button',{name:'Limpiar ahora'}));await user.click(screen.getByRole('button',{name:'Confirmar limpieza'}))
 expect(await screen.findByText(/1 imágenes eliminadas/)).toBeInTheDocument();expect(screen.getByText('abc: Imagen utilizada; conservada')).toBeInTheDocument()
 expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
})
