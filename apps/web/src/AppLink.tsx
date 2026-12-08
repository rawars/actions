import { forwardRef } from 'react'
import type { ComponentPropsWithoutRef } from 'react'
import { Link, useInRouterContext } from 'react-router-dom'
// API/OAuth destinations and external sites require normal browser navigation.
export const AppLink = forwardRef<HTMLAnchorElement, ComponentPropsWithoutRef<'a'>>(function AppLink({ href = '/', ...props }, ref) {
 if (href === '/api/github/connect') href += '?return_to=' + encodeURIComponent(window.location.pathname + window.location.search + window.location.hash)
 const internal = useInRouterContext() && href.startsWith('/') && !href.startsWith('//') && !href.startsWith('/api/') && !props.target && !props.download
 return internal ? <Link ref={ref} to={href} {...props}/> : <a ref={ref} href={href} {...props}/>
})
