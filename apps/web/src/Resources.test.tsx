import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { cleanup, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import Resources from './Resources'
import type { Inventory } from './Resources'
import type { ProjectRecord } from './ProjectHub'
const project:ProjectRecord={id:'p1',name:'demo',full_name:'team/demo',branch:'main',last_sha:'a'.repeat(40),last_checked_at:100,next_check_at:160,last_error:null,deployment:null,environment_count:0,deployments:[]}
const inventory:Inventory={configuration:{directory:'./',dockerfile:'Dockerfile',port:3000,image:null,volumes:[],networks:[]},images:[{id:'sha256:'+'a'.repeat(64),tags:['actions-build:job'],size:1048576,created_at:'2026-12-08',sha:'b'.repeat(40),deployment:'job',reference:'actions-build:job'}],volumes:[{name:'datos',docker_name:'actions-p1-datos',driver:'local',created_at:null,containers:0}],networks:[{name:'servicios',docker_name:'actions-p1-servicios',driver:'bridge',created_at:null,containers:0}],attached_networks:[{name:'bridge'}]}
const response=(value:unknown,status=200)=>Promise.resolve(new Response(JSON.stringify(value),{status,headers:{'Content-Type':'application/json'}}))
beforeEach(()=>vi.stubGlobal('fetch',vi.fn(()=>response(inventory))))
afterEach(()=>{cleanup();vi.unstubAllGlobals()})
it('shows project images on their own route without a nested resource tab menu',async()=>{
 render(<Resources project={project} section="images"/>);expect(await screen.findByText('actions-build:job')).toBeInTheDocument();expect(screen.getByRole('link',{name:'Configurar origen de la imagen'})).toHaveAttribute('href','/projects/p1/settings/container');expect(screen.queryByRole('group',{name:'Tipo de recurso'})).not.toBeInTheDocument();expect(vi.mocked(fetch)).toHaveBeenCalledTimes(1)
})
it('creates a project volume and keeps container changes explicit',async()=>{
 const user=userEvent.setup();render(<Resources project={project} section="volumes"/>);await screen.findByText('actions-p1-datos');await user.type(screen.getByRole('textbox',{name:'Nombre del volumen'}),'uploads');await user.click(screen.getByRole('button',{name:'Crear volumen'}));expect(await screen.findByRole('status')).toHaveTextContent('Volumen creado');const call=vi.mocked(fetch).mock.calls.find(([,options])=>options?.method==='POST');expect(call?.[0]).toBe('/api/projects/p1/resources');expect(JSON.parse(String(call?.[1]?.body))).toEqual({kind:'volume',name:'uploads'});expect(screen.getByRole('textbox',{name:'Nombre del volumen'})).toHaveValue('')
})
it('saves image, named mounts and project networks for the next deployment',async()=>{
 const user=userEvent.setup();render(<Resources project={project} section="container"/>);await screen.findByRole('button',{name:'Añadir montaje'});await user.selectOptions(screen.getByLabelText('Cómo preparar el contenedor'),'image');await user.type(screen.getByLabelText('Referencia de imagen'),'nginx:alpine');await user.click(screen.getByRole('button',{name:'Añadir montaje'}));await user.selectOptions(screen.getByLabelText('Volumen'),'datos');await user.click(screen.getByLabelText('Solo lectura'));await user.click(screen.getByLabelText('servicios',{exact:false}));await user.click(screen.getByRole('button',{name:'Guardar configuración'}));await waitFor(()=>expect(screen.getByRole('status')).toHaveTextContent('Se aplicará al siguiente commit'))
 const call=vi.mocked(fetch).mock.calls.find(([,options])=>options?.method==='POST');expect(call?.[0]).toBe('/api/projects/p1/container');expect(JSON.parse(String(call?.[1]?.body))).toMatchObject({image:'nginx:alpine',volumes:[{name:'datos',target:'/data',read_only:true}],networks:['servicios']})
})
it('shows only the published container network alongside project-owned networks',async()=>{
 render(<Resources project={project} section="networks"/>);expect(await screen.findByText('Redes del contenedor publicado')).toBeInTheDocument();expect(screen.getByText('Conectada')).toBeInTheDocument();expect(screen.getByText('actions-p1-servicios')).toBeInTheDocument()
})
