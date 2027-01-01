import { describe, expect, it } from 'vitest'
import type { ChatProject } from '@/lib/backend/projects'
import {
  currentPlace,
  markedPlace,
  newChatPlaces,
  placeBeside,
  placeGroups,
  placeWasChosen,
  projectStartFolder,
} from './new-chat-places'

const project = (id: string, ...folders: string[]): ChatProject => ({
  id,
  name: id,
  color: 'blue',
  folders,
  created_at_ms: 1,
  updated_at_ms: 1,
})
const saved = (path: string, last_used_at: number) => ({
  path,
  name: path.split('/').at(-1) ?? path,
  last_used_at,
})
const lastUsed = {
  current: null,
  chosen: false,
  lastWasNone: false,
  foldersRead: true,
}
const drawn = (places: ReturnType<typeof newChatPlaces>, query = '') =>
  placeGroups(places, markedPlace(places, lastUsed), query).groups.map(
    (group) => [group.value, group.items.map((item) => item.name)] as const,
  )

const web = project('web', '/w/web', '/w/web-docs')
const api = project('api', '/w/api')

describe('the places a new chat can start in', () => {
  it('lists projects, then folders that belong to none, then "No project"', () => {
    const places = newChatPlaces(
      [web, api],
      [saved('/w/notes', 5), saved('/w/api', 9), saved('/w/web/src', 7)],
    )
    expect(drawn(places)).toEqual([
      ['marked', ['api']],
      ['projects', ['web']],
      ['folders', ['notes']],
      ['none', ['No project']],
    ])
  })

  it('offers a project whose folder was never used in a chat', () => {
    expect(newChatPlaces([web, api], []).map((p) => p.name)).toEqual([
      'web',
      'api',
    ])
  })

  it('starts in the folder used last in that project', () => {
    const [place] = newChatPlaces([web], [saved('/w/web-docs', 3)])
    expect(place.folders).toEqual(['/w/web-docs', '/w/web'])
    expect(projectStartFolder(web, [web, api], ['/w/api', '/w/web-docs'])).toBe(
      '/w/web-docs',
    )
    expect(projectStartFolder(web, [web, api], ['/w/api'])).toBe('/w/web')
  })

  it('does not start a project in a folder of the project inside it', () => {
    const inner = project('inner', '/w/web/inner')
    expect(projectStartFolder(web, [web, inner], ['/w/web/inner'])).toBe(
      '/w/web',
    )
  })

  it('leaves out archived projects and folders', () => {
    const places = newChatPlaces(
      [web, api],
      [saved('/w/notes', 5)],
      (key) => key === 'chat-project:api' || key === 'project:/w/notes',
    )
    expect(places.map((p) => p.name)).toEqual(['web'])
  })

  it('finds by name and by folder, best match first, "No project" always', () => {
    const places = newChatPlaces(
      [project('my-api', '/w/one'), api, project('site', '/code/api-site')],
      [],
    )
    expect(drawn(places, 'API')).toEqual([
      ['projects', ['api', 'my-api', 'site']],
      ['none', ['No project']],
    ])
    expect(drawn(places, 'zzz')).toEqual([['none', ['No project']]])
    expect(placeGroups(places, null, 'zzz').matched).toBe(false)
  })

  it('finds a folder by its whole path, with a slash at its end too', () => {
    const places = newChatPlaces(
      [project('Shop', '/home/alex/code/shop'), web],
      [saved('/home/alex/notes', 1)],
    )
    expect(drawn(places, '/home/alex/code/shop')[0]).toEqual([
      'projects',
      ['Shop'],
    ])
    expect(drawn(places, ' /home/alex/notes/ ')[0][0]).toBe('folders')
    expect(drawn(places, '/w/web')[0]).toEqual(['projects', ['web']])
  })

  it('marks "No project" when the last new chat had none', () => {
    const places = newChatPlaces([web, api], [saved('/w/api', 9)])
    const marked = markedPlace(places, { ...lastUsed, lastWasNone: true })
    expect(marked?.place.kind).toBe('none')
    const { groups } = placeGroups(places, marked, '')
    expect(
      groups.flatMap((g) => g.items).filter((p) => p.kind === 'none'),
    ).toHaveLength(1)
  })
})

describe('the place beside a chat', () => {
  const beside = (
    chat: Parameters<typeof placeBeside>[0],
    recent: string[] = [],
    hasProjects = true,
  ) => placeBeside(chat, hasProjects ? [web, api] : [], recent, hasProjects)

  it('is its project, in the folder it works in', () => {
    expect(beside({ workingDir: '/w/web/src' }, ['/w/web/src/'])).toEqual({
      name: 'web',
      folder: '/w/web/src',
    })
  })

  it("is the project's folder used last when the chat works outside of it", () => {
    // Also inside of the repository, where nobody picked it.
    for (const workingDir of ['/trees/web-1', '/w/web/.worktrees/x']) {
      const worktree = { workingDir, projectId: 'web' }
      expect(beside(worktree)?.folder).toBe('/w/web')
      expect(beside(worktree, ['/w/web-docs'])?.folder).toBe('/w/web-docs')
    }
  })

  it('is none without a chat, or for one in no project', () => {
    expect(beside(null)).toBeNull()
    expect(beside({ workingDir: null, noProject: true })).toBeNull()
    expect(beside({ workingDir: '/w/notes' })).toBeNull()
    expect(beside({ workingDir: '/w/web', projectId: 'none' })).toBeNull()
  })

  it('is its folder on a harness without projects', () => {
    const notes = { workingDir: '/w/notes/' }
    expect(beside(notes, ['/w/notes'], false)).toEqual({
      name: 'notes',
      folder: '/w/notes/',
    })
    expect(beside(notes, [], false)).toBeNull()
  })
})

describe('where a chat is', () => {
  it('is its project, starting in the folder it has', () => {
    expect(
      currentPlace({ workingDir: '/w/web/src' }, [web, api], []),
    ).toMatchObject({
      id: 'project:web',
      folders: ['/w/web/src', '/w/web', '/w/web-docs'],
    })
    expect(
      currentPlace(
        { workingDir: '/elsewhere', projectId: 'api' },
        [web, api],
        [],
      ),
    ).toMatchObject({ id: 'project:api', folders: ['/elsewhere', '/w/api'] })
  })

  it('is a folder of no project, or nowhere', () => {
    expect(currentPlace({ workingDir: '/x/y' }, [web], [])).toMatchObject({
      id: 'folder:/x/y',
      name: 'y',
    })
    expect(
      currentPlace({ workingDir: '/w/web', projectId: 'none' }, [web], []),
    ).toMatchObject({ kind: 'folder' })
    expect(currentPlace({ workingDir: null }, [web], [])).toBeNull()
  })

  it('was chosen unless it was only filled in', () => {
    expect(
      placeWasChosen({ workingDir: '/w', workingDirPrefilled: true }),
    ).toBe(false)
    expect(placeWasChosen({ workingDir: null })).toBe(false)
    expect(placeWasChosen({ workingDir: '/w' })).toBe(true)
    expect(placeWasChosen({ noProject: true })).toBe(true)
    expect(
      placeWasChosen({
        workingDir: '/w',
        workingDirPrefilled: true,
        projectId: 'web',
      }),
    ).toBe(true)
  })
})
