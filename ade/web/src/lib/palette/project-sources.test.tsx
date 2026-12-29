import { describe, expect, it, vi } from 'vitest'
import type { ProjectSource } from '@/components/projects/add-project/sources'
import { projectSourceEntries } from './project-sources'
import { filterEntries, parseQuery } from './sources'

const source = (
  id: string,
  title: string,
  extra: Partial<ProjectSource> = {},
): ProjectSource => ({
  id,
  title,
  description: '',
  searchTerms: [],
  ready: true,
  hint: null,
  connect: null,
  byAddress: false,
  ...extra,
})
const sources = [
  source('local', 'Local folder', { searchTerms: ['directory', 'browse'] }),
  source('url', 'Git URL', { searchTerms: ['clone', 'repository'] }),
  source('github', 'GitHub repository', {
    searchTerms: ['clone', 'git'],
    ready: false,
  }),
]
const add = vi.fn()
const entries = projectSourceEntries(sources, add)
const find = (text: string) =>
  filterEntries(entries, text, parseQuery(text, 'all').kinds).map(
    (entry) => entry.id,
  )

describe('the ways to add a project in the palette', () => {
  it('are found by what people type for them', () => {
    expect(find('clone')).toEqual([
      'action:add-project:url',
      'action:add-project:github',
    ])
    expect(find('directory')).toEqual(['action:add-project:local'])
    expect(find('')).toEqual([])
  })

  it('open the page there, or its whole list when something is missing', () => {
    const [local, , github] = entries
    local.run()
    expect(add).toHaveBeenLastCalledWith('local')
    github.run()
    expect(add).toHaveBeenLastCalledWith(undefined)
    expect(local.keepOpen).toBe(true)
  })
})
