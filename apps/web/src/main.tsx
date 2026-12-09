import { BrowserRouter, Navigate, useLocation } from 'react-router-dom'
import { StrictMode, useEffect } from 'react'
import { createRoot } from 'react-dom/client'
import './index.css'
import App from './App.tsx'
import AdminAccess from './AdminAccess.tsx'
import GitHubSetup from './GitHubSetup.tsx'
import Deployments from './Deployments.tsx'
import ProjectHub from './ProjectHub.tsx'

function Root() {
 const { pathname } = useLocation()
 useEffect(() => {
  document.title = pathname === '/settings/github' ? 'Configurar GitHub · Actions' : pathname === '/new' ? 'Nuevo proyecto · Actions' : pathname === '/deployments' ? 'Despliegues · Actions' : 'Proyectos · Actions'
 }, [pathname])
 if (/^\/projects\/[^/]+\/resources$/.test(pathname)) return <Navigate replace to={pathname.replace(/resources$/, 'images')}/>
 return pathname === '/settings/github' ? <GitHubSetup/> : pathname === '/new' ? <App/> : pathname === '/deployments' ? <Deployments/> : <ProjectHub pathname={pathname}/>
}
createRoot(document.getElementById('root')!).render(<StrictMode><BrowserRouter><AdminAccess><Root/></AdminAccess></BrowserRouter></StrictMode>)
