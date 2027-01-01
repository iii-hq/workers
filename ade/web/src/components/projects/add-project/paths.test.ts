import { describe, expect, it } from 'vitest'
import { projectNamesFor } from './add-folder-project'
import {
  filterFilesystemBrowseEntries,
  getFilesystemBrowseTabCompletion,
} from './filesystem'
import {
  getBrowseParentPath,
  newProjectFolderName,
  resolvePastedPath,
  resolveProjectPathForDispatch,
} from './paths'

const entries = (...names: string[]) =>
  names.map((name) => ({ name, fullPath: `/w/${name}` }))
const found = (query: string, ...names: string[]) =>
  filterFilesystemBrowseEntries(entries(...names), query).visibleEntries.map(
    (entry) => entry.name,
  )

describe('paths', () => {
  it.each([
    ['~/a/../b/', null, '~/b'],
    ['~/..', null, '~/..'],
    ['//a//b/.', null, '/a/b'],
    ['../api', '/w/web', '/w/api'],
  ])('%s from %s is %s', (typed, cwd, path) => {
    expect(resolveProjectPathForDispatch(typed, cwd, '')).toBe(path)
  })

  it('know the folder above', () => {
    expect(getBrowseParentPath('/a/b/')).toBe('/a/')
    expect(getBrowseParentPath('/')).toBeNull()
    expect(getBrowseParentPath('~/')).toBeNull()
  })

  it('are taken as a shell writes them', () => {
    expect(resolvePastedPath('~/', "~/'/a b/c'")).toBe('/a b/c')
    expect(resolvePastedPath('', '/a\\ b')).toBe('/a b')
    expect(resolvePastedPath('/a', '/ab')).toBe('/ab')
  })

  it('get a plain name for a new project', () => {
    expect(newProjectFolderName('Größe & Büro')).toBe('grosse-buro')
    expect(newProjectFolderName('🎉')).toBe('project')
  })
})

describe('folders', () => {
  it('are found by name, by word, by letters, and without accents', () => {
    expect(found('we', 'my-web', 'web', 'wide', 'wxe')).toEqual([
      'web',
      'my-web',
      'wxe',
      'wide',
    ])
    expect(found('buro', 'Büro', '.buro')).toEqual(['Büro'])
    expect(found('.b', 'b', '.buro')).toEqual(['.buro'])
  })

  it('are completed to what they share', () => {
    const complete = (query: string, ...names: string[]) =>
      getFilesystemBrowseTabCompletion(entries(...names), query)
    expect(complete('w', 'web', 'website')).toEqual({
      name: 'web',
      isComplete: false,
    })
    expect(complete('webs', 'website')).toEqual({
      name: 'website',
      isComplete: true,
    })
    expect(complete('x', 'web')).toBeNull()
  })
})

describe("a project's name", () => {
  it('is the folder’s, then says where it is, and fits', () => {
    expect(projectNamesFor('/w/acme/web', [])[0]).toBe('web')
    expect(projectNamesFor('/w/acme/web', [{ name: 'Web' }])[0]).toBe(
      'acme/web',
    )
    const [, second] = projectNamesFor(`/${'x'.repeat(60)}`, [])
    expect(second).toBe(`${'x'.repeat(38)} 2`)
  })
})
