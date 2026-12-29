import { describe, expect, it, vi } from 'vitest'
import type { ChatProject } from '@/lib/backend/projects'
import { projectEntries } from './projects'
import { filterEntries, parseQuery } from './sources'

const project = (id: string, ...folders: string[]): ChatProject => ({
  id,
  name: id,
  color: 'teal',
  folders,
  created_at_ms: 1,
  updated_at_ms: 1,
})
const projects = [
  project('shop', '/w/shop', '/w/shop-docs'),
  project('weather', '/w/rain'),
  project('empty'),
]
const find = (text: string) =>
  filterEntries(
    projectEntries(projects, [], () => {}),
    text,
    parseQuery(text, 'all').kinds,
  ).map((entry) => entry.title)

describe('projects in the palette', () => {
  it('are found by name and by folder', () => {
    expect(find('sho')).toEqual(['shop'])
    expect(find('rain')).toEqual(['weather'])
  })

  it('wait until something is typed', () => {
    expect(find('')).toEqual([])
  })

  it('start a chat in the folder used last there', () => {
    const start = vi.fn()
    projectEntries(projects, ['/w/shop-docs'], start)[0].run()
    expect(start).toHaveBeenCalledWith('/w/shop-docs')
  })

  it('leave out a project without a folder', () => {
    expect(find('empty')).toEqual([])
  })
})
