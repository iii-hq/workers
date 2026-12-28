import { expect, it, vi } from 'vitest'
import {
  __resetFileSearchCacheForTests,
  searchWorkspaceFiles,
} from './file-search'
import { foldersAt, isFolderPath } from './folder-paths'
import { rankMentions } from './mention-search'

const dir = (path: string, kind = 'dir') => ({
  path,
  name: path.slice(path.lastIndexOf('/') + 1),
  kind,
})
/** A link shows under its own name, not under the one it leads to. */
const LINK = '/home/ada/work/'
const FOLDERS: Record<string, ReturnType<typeof dir>[]> = {
  '/': [dir('/srv'), dir('/home')],
  '/home': [dir('/home/ada')],
  '/home/ada': [
    dir('/home/ada/notes'),
    dir('/home/ada/.config'),
    { ...dir('/mnt/data/w24'), name: 'work' },
    dir('/home/ada/Code'),
    dir('/home/ada/code (old)'),
    dir('/home/ada/code.txt', 'file'),
  ],
}
const machine = (roots = ['/', '/home/ada']) =>
  vi.fn(async (id: string, input: unknown) =>
    id === 'shell::workspace::roots'
      ? { roots }
      : { entries: FOLDERS[(input as { path: string }).path] ?? [] },
  )
const paths = async (query: string, call = machine()) =>
  (await foldersAt(query, call)).map((hit) => hit.path)

it.each([
  ['~', ['/home/ada/']],
  ['~/', ['/home/ada/', '/home/ada/Code/', '/home/ada/notes/', LINK]],
  ['~/wo', [LINK]],
  ['~/co', ['/home/ada/Code/']],
  ['~/.', ['/home/ada/.config/']],
  ['/home/ada/no', ['/home/ada/notes/']],
  ['/', ['/home/', '/srv/']],
  ['/nowhere/x', []],
  ['//', ['/home/', '/srv/']],
])('lists the folders at %s', async (query, want) => {
  expect(await paths(query)).toEqual(want)
})

it('lists nothing at ~ when no root looks like a home', async () => {
  expect(await paths('~/code', machine(['/work']))).toEqual([])
})

it.each(['src/a.ts', 'readme', '~backup', ''])('searches for %j', (query) =>
  expect(isFolderPath(query)).toBe(false),
)

const search = async (query: string, project: string[] = []) => {
  __resetFileSearchCacheForTests()
  const folders = machine()
  return searchWorkspaceFiles('/w', query, {}, (id, input) =>
    id === 'coder::search'
      ? Promise.resolve({
          path_matches: project.map((path) => ({ path, kind: 'dir' })),
        })
      : folders(id, input),
  )
}
const rows = (query: string, hits: Awaited<ReturnType<typeof search>>) =>
  rankMentions(query, [], hits).map((row) => 'path' in row && row.path)

it('keeps the order of the listing in the menu', async () => {
  const listed = await search('~/')
  expect(rows('~/', listed)).toEqual([
    '/home/ada/',
    '/home/ada/Code/',
    '/home/ada/notes/',
    LINK,
  ])
  // Typed on before the next list is here: nothing the person has typed past.
  expect(rows('~/co', listed)).toEqual(['/home/ada/Code/'])
  expect(rows('~/', await search('src', ['/w/src']))).toEqual([])
})

it('finds the project’s own paths first with a leading slash', async () => {
  const hits = await search('/home', ['/w/src/home', '/w/h-o-me/x'])
  expect(rows('/home', hits)).toEqual(['src/home/', '/home/'])
})
