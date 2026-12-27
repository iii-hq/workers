import { beforeEach, describe, expect, it, vi } from 'vitest'
import { parseProjectFile, readProjectFile } from './project-file'

const engine = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => engine }))

const path = '/work/acme/iii.project.json'
const none = { path: null, name: null, color: null, ignored: [], error: null }

beforeEach(() => {
  engine.call.mockReset()
})

describe("a repository's own file", () => {
  it('is asked for by the folders', async () => {
    engine.call.mockResolvedValue({ ...none, path, name: 'Acme' })
    const folders = ['/work/acme', '/work/api']
    expect(await readProjectFile(folders)).toEqual({
      path,
      name: 'Acme',
      ignored: [],
    })
    expect(engine.call.mock.calls).toEqual([
      ['shell::workspace::project-file', { folders }],
    ])
  })

  it('is none when no folder has one', () => {
    expect(parseProjectFile(none)).toBeNull()
    expect(parseProjectFile(null)).toBeNull()
    expect(parseProjectFile('text')).toBeNull()
  })

  it('counts with what a project can have', () => {
    const color = 'teal'
    expect(parseProjectFile({ path, name: 'ä'.repeat(40), color })).toEqual({
      path,
      name: 'ä'.repeat(40),
      color,
      ignored: [],
    })
    // A colour a newer ide knows, a name no project can have.
    expect(
      parseProjectFile({ path, name: 'ä'.repeat(41), color: 'neon' }),
    ).toEqual({ path, ignored: [] })
  })

  it('keeps what was left out, and why', () => {
    const ignored = [{ field: 'env', reason: "a repository can't set this" }]
    expect(
      parseProjectFile({
        path,
        error: 'line 3: expected a value',
        ignored: [...ignored, { field: 'x' }, null, 'text'],
      }),
    ).toEqual({ path, error: 'line 3: expected a value', ignored })
  })
})
