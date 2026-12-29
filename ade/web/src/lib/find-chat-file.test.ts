import { describe, expect, it, vi } from 'vitest'
import { findChatFile } from './find-chat-file'

/** The worker, with these files on its disk. */
function worker(files: string[], over: { truncated?: boolean } = {}) {
  return vi.fn(async (id: string, payload: Record<string, unknown>) => {
    if (id === 'coder::read-file') {
      const paths = payload.paths as { path: string }[]
      return {
        results: paths.map(({ path }) =>
          files.some((file) => file === path || file.startsWith(`${path}/`))
            ? { path, success: true }
            : { path, success: false, error: { code: 'C211' } },
        ),
      }
    }
    const [glob] = payload.include_globs as string[]
    const end = glob.replace(/^\*\*/, '').replace(/\\/g, '')
    const { root } = payload.fs_scope as { root: string }
    const matches = files.filter(
      (file) => file.startsWith(`${root}/`) && file.endsWith(end),
    )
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

  it('looks in the folders the agent worked in', async () => {
    const worked = async () => ['/repo/packages/api', '/other', '/other/old']
    const find = (path: string, files: string[]) =>
      findChatFile(path, '/repo', worker(files), worked)
    // Where the agent stood tells which of two is meant; the latest goes first.
    const two = ['/repo/packages/api/gate.ts', '/repo/packages/web/gate.ts']
    expect(await find('gate.ts', two)).toBe(two[0])
    expect(await find('a.ts', ['/other/old/a.ts', '/other/a.ts'])).toBe(
      '/other/a.ts',
    )
    // A short path in another checkout, after the chat's own folder.
    expect(await find('a.ts', ['/other/src/a.ts'])).toBe('/other/src/a.ts')
    expect(await find('a.ts', ['/other/src/a.ts', '/repo/src/a.ts'])).toBe(
      '/repo/src/a.ts',
    )
    await expect(
      find('a.ts', ['/other/x/a.ts', '/other/y/a.ts']),
    ).rejects.toThrow('Several files fit: /other/x/a.ts, /other/y/a.ts.')
  })

  it('passes over a folder that is gone', async () => {
    const call = worker(['/other/src/a.ts'])
    const worked = async () => ['/gone', '/other']
    expect(await findChatFile('a.ts', '/repo', call, worked)).toBe(
      '/other/src/a.ts',
    )
    expect(JSON.stringify(call.mock.calls.slice(2))).not.toContain('/gone')
  })

  it.each<[string, unknown]>([
    ['fails', new Error('too slow')],
    ['is cut off with nothing', { path_matches: [], truncated: true }],
    [
      'is cut off after one',
      { path_matches: [{ path: '/repo/src/a.ts' }], truncated: true },
    ],
  ])(
    'opens nothing from elsewhere when the search in the chat’s folder %s',
    async (_, answer) => {
      const disk = worker(['/other/src/a.ts'])
      const call: typeof disk = vi.fn(async (id, payload) => {
        const { root } = (payload.fs_scope ?? {}) as { root?: string }
        if (root !== '/repo') return disk(id, payload)
        if (answer instanceof Error) throw answer
        return answer as Awaited<ReturnType<typeof disk>>
      })
      const find = findChatFile('a.ts', '/repo', call, async () => ['/other'])
      expect(await find).toBe('/repo/a.ts')
    },
  )

  it('opens no older copy when the latest folder does not say', async () => {
    const call = vi.fn(
      async (_: string, { paths }: Record<string, unknown>) => ({
        results: (paths as { path: string }[]).map(({ path }) =>
          path.startsWith('/old')
            ? { success: true }
            : { error: { code: path.startsWith('/new') ? 'C216' : 'C211' } },
        ),
      }),
    )
    const worked = async () => ['/new', '/old']
    expect(await findChatFile('a.ts', '/repo', call, worked)).toBe('/repo/a.ts')
  })

  it('asks for those folders only when nothing is there', async () => {
    const worked = vi.fn().mockRejectedValue(new Error('away'))
    const files = ['/repo/a.ts', '/repo/src/b.ts']
    await findChatFile('a.ts', '/repo', worker(files), worked)
    expect(worked).not.toHaveBeenCalled()
    expect(await findChatFile('b.ts', '/repo', worker(files), worked)).toBe(
      '/repo/src/b.ts',
    )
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
