import { describe, expect, it, vi } from 'vitest'
import { findChatFile } from './find-chat-file'

/** The worker, with these files on its disk. */
function worker(files: string[], over: { truncated?: boolean } = {}) {
  return vi.fn(async (id: string, payload: Record<string, unknown>) => {
    if (id === 'coder::read-file') {
      const paths = payload.paths as { path: string }[]
      return {
        results: paths.map(({ path }) =>
          files.includes(path)
            ? { path, success: true }
            : { path, success: false, error: { code: 'C211' } },
        ),
      }
    }
    const [glob] = payload.include_globs as string[]
    const end = glob.replace(/^\*\*/, '').replace(/\\/g, '')
    const matches = files.filter((file) => file.endsWith(end))
    return {
      path_matches: matches.map((path) => ({ path, kind: 'file' })),
      ...over,
    }
  })
}

describe('findChatFile', () => {
  it('takes the path as it is written when it is there', async () => {
    const call = worker(['/repo/gate.ts', '/repo/src/gate.ts'])
    expect(await findChatFile('gate.ts', '/repo/', call)).toBe('/repo/gate.ts')
    expect(call).toHaveBeenCalledTimes(1)
  })

  it.each([
    ['gate.ts', '/repo/packages/api/src/gate.ts'],
    ['src/gate.ts', '/repo/packages/api/src/gate.ts'],
    ['[id].tsx', '/repo/app/[id].tsx'],
  ])('finds the only file %s can mean', async (path, file) => {
    const call = worker([file, '/repo/packages/api/src/other.ts'])
    expect(await findChatFile(path, '/repo/', call)).toBe(file)
    expect(call.mock.calls[1][1]).toMatchObject({
      fs_scope: { root: '/repo' },
      search_content: false,
    })
  })

  it('takes a path from the repository’s root in a folder of it', async () => {
    const call = worker([
      '/repo/ade/web/src/a.ts',
      '/repo/ade/web/old/src/a.ts',
    ])
    expect(await findChatFile('ade/web/src/a.ts', '/repo/ade/web', call)).toBe(
      '/repo/ade/web/src/a.ts',
    )
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('names the files when several fit, and opens none', async () => {
    const call = worker(['/repo/a/gate.ts', '/repo/b/gate.ts'])
    await expect(findChatFile('gate.ts', '/repo', call)).rejects.toThrow(
      'Several files fit: a/gate.ts, b/gate.ts.',
    )
  })

  it('leaves it to the IDE when nothing fits or nobody can say', async () => {
    expect(await findChatFile('gone.ts', '/repo', worker([]))).toBe(
      '/repo/gone.ts',
    )
    const away = vi.fn().mockRejectedValue(new Error('away'))
    expect(await findChatFile('gate.ts', '/repo', away)).toBe('/repo/gate.ts')
    const cut = worker(['/repo/a/gate.ts'], { truncated: true })
    expect(await findChatFile('gate.ts', '/repo', cut)).toBe('/repo/gate.ts')
    const denied = vi.fn().mockResolvedValue({
      results: [{ success: false, error: { code: 'C218' } }],
    })
    expect(await findChatFile('gate.ts', '/repo', denied)).toBe('/repo/gate.ts')
    expect(denied).toHaveBeenCalledTimes(1)
  })

  it('looks nowhere else for a path that says exactly where', async () => {
    const call = worker(['/repo/src/gate.ts'])
    expect(await findChatFile('./gate.ts', '/repo', call)).toBe(
      '/repo/./gate.ts',
    )
    expect(await findChatFile('../gate.ts', '/repo', call)).toBe(
      '/repo/../gate.ts',
    )
    expect(call).not.toHaveBeenCalled()
  })
})
