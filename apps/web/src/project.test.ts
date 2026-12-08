import { afterEach, describe, expect, it } from 'vitest'
import { projectSchema, saveDraft, validateVariables } from './project'
const valid = { repository:'https://github.com/rawars/demo', name:'my-app', branch:'main', directory:'./', dockerfile:'Dockerfile', port:'3000', automatic:true }
afterEach(() => localStorage.clear())
describe('project configuration', () => {
 it('rejects credential URLs, invalid names and invalid ports', () => {
  for (const patch of [{repository:'https://token@github.com/rawars/demo'}, {name:'Bad Name'}, {port:'65536'}, {port:'0'}, {port:'3000.5'}, {branch:'bad..branch'}]) expect(projectSchema.safeParse({...valid,...patch}).success).toBe(false)
 })
 it('validates variable keys and rejects duplicate keys', () => {
  expect(validateVariables([{id:'1',key:'1BAD',value:'secret'}])).not.toBe('')
  expect(validateVariables([{id:'1',key:'TOKEN',value:'a'},{id:'2',key:'TOKEN',value:'b'}])).toContain('repetida')
  expect(validateVariables([{id:'1',key:'TOKEN',value:'secret'}])).toBe('')
 })
 it('saves configuration without environment values', () => {
  saveDraft(projectSchema.parse(valid))
  expect(JSON.parse(localStorage.getItem('actions:project-draft')!)).toMatchObject({name:'my-app',port:3000})
  expect(localStorage.getItem('actions:project-draft')).not.toContain('environment')
 })
})
