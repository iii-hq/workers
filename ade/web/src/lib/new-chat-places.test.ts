import { describe, expect, it } from 'vitest'
import type { ChatProject } from '@/lib/backend/projects'
import {
  markedPlace,
  newChatPlaces,
  placeGroups,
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
const drawn = (places: ReturnType<typeof newChatPlaces>, query = '') =>
  placeGroups(places, markedPlace(places, false), query).groups.map(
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
      ['last', ['api']],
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
    expect(placeGroups(places, places[0], 'zzz').matched).toBe(false)
  })

  it('marks "No project" when the last new chat had none', () => {
    const places = newChatPlaces([web, api], [saved('/w/api', 9)])
    const marked = markedPlace(places, true)
    expect(marked.kind).toBe('none')
    const { groups } = placeGroups(places, marked, '')
    expect(
      groups.flatMap((g) => g.items).filter((p) => p.kind === 'none'),
    ).toHaveLength(1)
  })
})
