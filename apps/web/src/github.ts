export type DetectionSettings = { interval_seconds: number }
export type GitHubStatus = { configured: boolean; admin_authenticated?: boolean; public_url: string; app_slug: string | null; user: { login: string } | null; detection?: DetectionSettings }
export type Repository = { id: number; installation_id: number; name: string; full_name: string; owner: string; private: boolean; default_branch: string; html_url: string; archived: boolean }
export type RepositoryResponse = { repositories: Repository[]; accounts: string[]; login: string; install_url: string }
export class ApiError extends Error { status: number; constructor(message: string, status: number) { super(message); this.status = status } }
export async function api<T>(path: string, options: RequestInit = {}): Promise<T> {
 let response: Response
 try { response = await fetch(path, { credentials: 'same-origin', ...options }) }
 catch (error) { if (error instanceof DOMException && error.name === 'AbortError') throw error; throw new ApiError('No se pudo conectar con la API. Comprueba que el servidor esté iniciado y vuelve a intentar.', 0) }
 let data
 try { data = await response.json() } catch { throw new ApiError('La API no está disponible. Comprueba la configuración del servidor.', response.status) }
 if (response.status === 401 && data.error === 'Inicia sesión como administrador.') window.dispatchEvent(new Event('actions-admin-expired'))
 if (!response.ok) throw new ApiError(data.error ?? 'No se pudo completar la solicitud.', response.status)
 return data as T
}
