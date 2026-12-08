import { z } from 'zod'
export const projectSchema = z.object({
  repository: z.string().trim().url('Introduce una URL válida.').refine(value => { try { const u = new URL(value); return u.protocol === 'https:' && !u.username && !u.password && !u.search && !u.hash && u.pathname.split('/').filter(Boolean).length >= 2 } catch { return false } }, 'Usa una URL HTTPS de repositorio sin credenciales ni parámetros.'),
  name: z.string().trim().min(1, 'Escribe el nombre del proyecto.').max(63, 'Usa un máximo de 63 caracteres.').regex(/^[a-z0-9]+(?:-[a-z0-9]+)*$/, 'Usa minúsculas, números y guiones entre palabras.'),
  branch: z.string().trim().min(1, 'Indica la rama que se desplegará.').refine(v => !/[\s~^:?*[\\]/.test(v) && !v.includes('..') && !v.startsWith('-') && !v.endsWith('/') && !v.includes('@{'), 'Introduce un nombre de rama válido.'),
  directory: z.string().trim().min(1, 'Indica el directorio raíz.'),
  dockerfile: z.string().trim().min(1, 'Indica la ruta del Dockerfile.'),
  port: z.coerce.number().int().min(1, 'El puerto debe estar entre 1 y 65535.').max(65535, 'El puerto debe estar entre 1 y 65535.'),
  automatic: z.boolean(),
  github: z.object({repositoryId: z.number().int().positive(), installationId: z.number().int().positive()}).optional(),
})
export type Project = z.output<typeof projectSchema>
export type EnvironmentVariable = { id: string; key: string; value: string }
export function validateVariables(rows: EnvironmentVariable[]) {
 const used = new Set<string>()
 for (const row of rows) {
  if (!row.key && !row.value) continue
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(row.key)) return 'Cada variable necesita una clave válida: letras, números y guiones bajos; no puede empezar con un número.'
  if (used.has(row.key)) return `La clave ${row.key} está repetida.`
  used.add(row.key)
 }
 return ''
}
export function saveDraft(project: Project) {
 // Secret values never enter browser persistence.
 localStorage.setItem('actions:project-draft', JSON.stringify({ ...project, savedAt: new Date().toISOString() }))
}
