import { afterEach, expect, it } from 'vitest'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import Pipeline, { PipelineExecution } from './Pipeline'
import type { PipelineRun } from './Pipeline'
import type { ProjectRecord } from './ProjectHub'
const run:PipelineRun={file:'actions.yaml',version:1,digest:'a'.repeat(64),steps:[{id:'test-0',name:'Go tests',kind:'test',status:'failed',started_at_ms:1000,finished_at_ms:3500,logs:['assertion failed'],},{id:'build',name:'Construir imagen',kind:'build',status:'skipped',started_at_ms:null,finished_at_ms:null,logs:[]},{id:'deploy',name:'Desplegar',kind:'deploy',status:'skipped',started_at_ms:null,finished_at_ms:null,logs:[]}]}
const project:ProjectRecord={id:'p',name:'demo',full_name:'team/demo',branch:'main',last_sha:'b'.repeat(40),last_checked_at:100,next_check_at:160,last_error:null,deployment:null,environment_count:0,deployments:[]}
afterEach(cleanup)
it('shows the failed test, truthful skipped stages and separately selectable logs',async()=>{
 const user=userEvent.setup();render(<PipelineExecution run={run} logs={['global diagnostic']}/>);expect(screen.getByLabelText('Logs de etapa Go tests')).toHaveTextContent('assertion failed');expect(screen.getByText('Fallido · 2,5 s')).toBeInTheDocument();await user.click(screen.getByRole('button',{name:/2\. Construir imagen/}));expect(screen.getByLabelText('Logs de etapa Construir imagen')).toHaveTextContent('Esta etapa se omitió.');await user.click(screen.getByRole('button',{name:'Todos los logs'}));expect(screen.getByLabelText('Logs completos del pipeline')).toHaveTextContent('global diagnostic')
})
it('follows new running stages while preserving explicit log selection',async()=>{
 const user=userEvent.setup();const running={...run,steps:run.steps.map((s,i)=>({...s,status:i===0?'running':'pending',finished_at_ms:null}))};const {rerender}=render(<PipelineExecution run={running}/>);expect(screen.getByLabelText('Logs de etapa Go tests')).toBeInTheDocument();const building={...run,steps:run.steps.map((s,i)=>({...s,status:i===0?'passed':i===1?'running':'pending'}))};rerender(<PipelineExecution run={building}/>);expect(screen.getByLabelText('Logs de etapa Construir imagen')).toBeInTheDocument();await user.click(screen.getByRole('button',{name:/1\. Go tests/}));rerender(<PipelineExecution run={building}/>);expect(screen.getByLabelText('Logs de etapa Go tests')).toBeInTheDocument();await user.click(screen.getByRole('button',{name:'Seguir ejecución'}));expect(screen.getByLabelText('Logs de etapa Construir imagen')).toBeInTheDocument()
})
it('keeps the page brief and opens YAML help in an accessible dismissible modal',async()=>{
 const user=userEvent.setup();render(<Pipeline project={project}/>);expect(screen.queryByRole('dialog')).not.toBeInTheDocument();expect(screen.queryByLabelText('Ejemplo de pipeline YAML')).not.toBeInTheDocument();expect(screen.queryByText('Del repositorio al despliegue')).not.toBeInTheDocument();expect(screen.getByText(/Formatos admitidos/)).toHaveTextContent('actions.yml');await user.click(screen.getByRole('button',{name:'Información del pipeline'}));expect(screen.getByRole('dialog',{name:'Información del pipeline'})).toBeInTheDocument();expect(screen.getByLabelText('Ejemplo de pipeline YAML')).toHaveTextContent('version: 1');expect(screen.getByRole('link',{name:'Configurar el contenedor'})).toHaveAttribute('href','/projects/p/settings/container');await user.keyboard('{Escape}');expect(screen.queryByRole('dialog')).not.toBeInTheDocument();expect(screen.getByRole('button',{name:'Información del pipeline'})).toHaveFocus()
})
it('links the exact commit file and its execution once detected',()=>{
 const job={id:'job',pipeline:run,watch_id:'p',repository:'team/demo',sha:'b'.repeat(40),status:'failed',created_at:100,updated_at:120,logs:[],url:null,container:null,options:{directory:'.',dockerfile:'Dockerfile',port:3000}};render(<Pipeline project={{...project,deployments:[job]}}/>);expect(screen.getByRole('link',{name:'Ver archivo'})).toHaveAttribute('href',`https://github.com/team/demo/blob/${job.sha}/actions.yaml`);expect(screen.getByRole('link',{name:'Ver ejecución'})).toHaveAttribute('href','/projects/p/deployments/job')
})
it('shows global validation errors when every execution stage was skipped',()=>{
 render(<PipelineExecution run={{...run,steps:run.steps.map(s=>({...s,status:'skipped'}))}} logs={['La red no pertenece a este proyecto.']}/>);expect(screen.getByLabelText('Logs completos del pipeline')).toHaveTextContent('La red no pertenece a este proyecto.')
})
