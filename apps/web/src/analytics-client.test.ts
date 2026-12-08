/// <reference types="node" />
import source from '../../api/src/analytics-client.js?raw'
import { runInNewContext } from 'node:vm'
import { expect, it, vi } from 'vitest'
function harness(options:{dnt?:string;gpc?:boolean;blockedStorage?:boolean}={}){
 const callbacks:Record<string,()=>void>={},location={pathname:'/home'},fetch=vi.fn((_url:string,_options:{body:string;credentials:string})=>Promise.resolve()),storage=new Map<string,string>()
 let serial=0
 const context={window:{__actionsAnalytics:false},navigator:{doNotTrack:options.dnt,globalPrivacyControl:options.gpc},location,document:{readyState:'loading',referrer:'https://search.example/query?private=value'},crypto:{randomUUID:()=>`00000000-0000-4000-8000-${String(++serial).padStart(12,'0')}`},sessionStorage:{getItem:(key:string)=>{if(options.blockedStorage)throw Error('blocked');return storage.get(key)},setItem:(key:string,value:string)=>storage.set(key,value)},history:{pushState:vi.fn(),replaceState:vi.fn()},performance:{getEntriesByType:()=>[{loadEventEnd:123}]},fetch,URL,innerWidth:500,addEventListener:(name:string,fn:()=>void)=>callbacks[name]=fn,setTimeout:(fn:()=>void)=>fn()}
 runInNewContext(source,context)
 return {context,callbacks,fetch,location}
}
it('tracks the initial page and SPA pathname changes once, omitting sensitive URLs',()=>{
 const h=harness();h.context.history.replaceState();expect(h.fetch).not.toHaveBeenCalled();h.callbacks.load()
 expect(h.fetch).toHaveBeenCalledTimes(1)
 const first=JSON.parse(h.fetch.mock.calls[0][1].body);expect(first.path).toBe('/home');expect(first.load_ms).toBe(123);expect(first.referrer).toBe('https://search.example');expect(first.device).toBe('mobile')
 h.location.pathname='/pricing';h.context.history.pushState();h.context.history.replaceState();expect(h.fetch).toHaveBeenCalledTimes(2)
 expect(JSON.parse(h.fetch.mock.calls[1][1].body).load_ms).toBeNull()
 h.location.pathname='/home';h.callbacks.popstate();expect(h.fetch).toHaveBeenCalledTimes(3)
 expect(h.fetch.mock.calls[0][0]).toBe('/_actions/events');expect(h.fetch.mock.calls[0][1].credentials).toBe('omit')
})
it('respects browser privacy signals and works when session storage is blocked',()=>{
 for(const option of [{dnt:'1'},{gpc:true}]){const h=harness(option);expect(h.callbacks.load).toBeUndefined();expect(h.fetch).not.toHaveBeenCalled()}
 const h=harness({blockedStorage:true});h.callbacks.load();expect(h.fetch).toHaveBeenCalledOnce()
})
it('never throws analytics failures into application history calls',async()=>{
 for(const failure of ['performance','transport','crypto','referrer']){
  const h=harness();h.callbacks.load()
  const original=h.context.history.pushState
  if(failure==='performance')h.context.performance.getEntriesByType=()=>{throw Error('unavailable')}
  if(failure==='transport')h.context.fetch.mockImplementation(()=>{throw Error('offline')})
  if(failure==='crypto')h.context.crypto.randomUUID=()=>{throw Error('unsupported')}
  if(failure==='referrer')h.context.document.referrer='invalid url'
  h.location.pathname='/new-route'
  expect(()=>original()).not.toThrow()
 }
 const h=harness();h.context.fetch.mockImplementation(()=>Promise.reject(Error('offline')));expect(()=>h.callbacks.load()).not.toThrow();await Promise.resolve()
})
