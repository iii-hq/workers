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
            : {
                path,
                success: false,
                error: {
                  code: files.some((file) => file.startsWith(`${path}/`))
                    ? 'C210'
                    : 'C211',
                },
              },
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

  const all =
    (...folders: string[]) =>
    async () => ({
      folders,
      former: [],
      complete: true,
    })
  /** A click on `path` in a chat in /repo. */
  const find = (path: string, files: string[], ...folders: string[]) =>
    findChatFile(path, '/repo', worker(files), all(...folders))

  it('takes a path from a folder the agent worked in', async () => {
    const other = ['/other/src/a.ts', '/repo/b.ts']
    expect(await find('src/a.ts', other, '/repo/x', '/other')).toBe(other[0])
    // In the chat's own folder it wins, wherever the agent went.
    const both = ['/other/src/a.ts', '/repo/src/a.ts']
    expect(await find('src/a.ts', both, '/other')).toBe(both[1])
  })

  it('opens none when that folder is not the only one with such a file', async () => {
    const deeper = ['/other/a.ts', '/repo/server/a.ts']
    await expect(find('a.ts', deeper, '/other')).rejects.toThrow(
      'Several files fit: /other/a.ts, server/a.ts.',
    )
    const copies = ['/new/a.ts', '/old/a.ts']
    await expect(find('a.ts', copies, '/new', '/old')).rejects.toThrow(
      'Several files fit: /new/a.ts, /old/a.ts.',
    )
    // One file, found in two ways.
    const one = ['/repo/api/a.ts']
    expect(await find('a.ts', one, '/repo/api')).toBe(one[0])
  })

  it('knows the chat’s own checkout by its other path', async () => {
    // `/link` leads to `/real`, as `/Users/ann` may to `/home/ann`.
    const real = (path: string) => path.replace(/^\/link/, '/real')
    const disk = worker([
      '/real/.git/HEAD',
      '/real/web/src/a.ts',
      '/real/ide/a.ts',
    ])
    const call: typeof disk = vi.fn(async (id, payload) =>
      disk(
        id,
        JSON.parse(JSON.stringify(payload).replaceAll('"/link', '"/real')),
      ),
    )
    for (const [chat, went] of [
      ['/real/web', '/link/web'],
      ['/link/web', '/real/web'],
    ]) {
      const found = findChatFile('a.ts', chat, call, all(went))
      expect(await found).toBe(real('/link/web/src/a.ts'))
    }
  })

  it('knows one file by two paths, through a symlink', async () => {
    const real = '/repo/api/a.ts'
    const disk = worker([real, '/link/a.ts'])
    const call: typeof disk = vi.fn(async (id, payload) => {
      const answer = await disk(id, payload)
      const { results } = answer as { results?: { path?: string }[] }
      for (const result of results ?? [])
        if (result.path === '/link/a.ts') result.path = real
      return answer
    })
    const found = findChatFile('a.ts', '/repo', call, all('/link'))
    expect(await found).toBe(real)
  })

  it('searches another checkout, and no other folder', async () => {
    for (const git of ['/other/.git/HEAD', '/other/.git'])
      expect(await find('a.ts', [git, '/other/src/a.ts'], '/other')).toBe(
        '/other/src/a.ts',
      )
    expect(await find('a.ts', ['/tmp/old/a.ts'], '/tmp')).toBe('/repo/a.ts')
    expect(await find('a.ts', ['/repo/src/a.ts'], '/gone')).toBe(
      '/repo/src/a.ts',
    )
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
      const disk = worker(['/other/a.ts'])
      const call: typeof disk = vi.fn(async (id, payload) => {
        if (!payload.fs_scope) return disk(id, payload)
        if (answer instanceof Error) throw answer
        return answer as Awaited<ReturnType<typeof disk>>
      })
      const found = findChatFile('a.ts', '/repo', call, all('/other'))
      expect(await found).toBe('/repo/a.ts')
    },
  )

  it('counts what is in another checkout, not only the first hit', async () => {
    const files = ['/old/a.ts', '/new/.git', '/new/api/a.ts']
    await expect(find('a.ts', files, '/new', '/old')).rejects.toThrow(
      'Several files fit: /old/a.ts, /new/api/a.ts.',
    )
  })

  it.each([
    ['is in the chat’s folder', '/repo/src/a.ts', '/repo/src/a.ts'],
    ['is elsewhere', '/old/a.ts', '/repo/a.ts'],
  ])(
    'is careful when the IDE may not read a folder and the file %s',
    async (_, file, expected) => {
      const disk = worker([file])
      const call: typeof disk = vi.fn(async (id, payload) => {
        if (!JSON.stringify(payload).includes('/shut')) return disk(id, payload)
        throw new Error('handler error: {"code":"C215","message":"no"}')
      })
      const found = findChatFile('a.ts', '/repo', call, all('/shut', '/old'))
      expect(await found).toBe(expected)
    },
  )

  it.each([
    ['is in the chat’s folder', '/repo/src/a.ts', '/repo/src/a.ts'],
    ['is elsewhere', '/old/a.ts', '/repo/a.ts'],
  ])(
    'is careful when not all folders are known and the file %s',
    async (_, file, expected) => {
      const some = async () => ({
        folders: ['/old'],
        former: [],
        complete: false,
      })
      const found = findChatFile('a.ts', '/repo', worker([file]), some)
      expect(await found).toBe(expected)
    },
  )

  it.each([
    ['a subfolder of another checkout', '/wt', '/wt/web'],
    ['a worktree in the chat’s folder', '/m/web/.wt/1', '/m/web/.wt/1/web'],
    ['another part of the chat’s checkout', '/m', '/m/ide'],
  ])('counts what is in %s', async (_, top, folder) => {
    const disk = worker([`${top}/.git/HEAD`, `${folder}/x/a.ts`])
    const call: typeof disk = vi.fn(async (id, payload) =>
      // The chat's own search passes over what Git ignores.
      (payload.fs_scope as { root?: string })?.root === '/m/web'
        ? { path_matches: [{ path: '/m/web/src/a.ts', kind: 'file' }] }
        : disk(id, payload),
    )
    const found = findChatFile('a.ts', '/m/web', call, all(folder))
    await expect(found).rejects.toThrow('Several files fit')
  })

  it('counts a former folder of the chat only when it has none where it is', async () => {
    const chat = (files: string[]) =>
      findChatFile('x.ts', '/wt', worker(files), async () => ({
        folders: [],
        former: ['/wt', '/main'],
        complete: true,
      }))
    const files = ['/main/.git/HEAD', '/main/src/x.ts', '/wt/.git']
    expect(await chat(files)).toBe('/main/src/x.ts')
    expect(await chat([...files, '/wt/src/x.ts'])).toBe('/wt/src/x.ts')
  })

  it('looks in the rest of the chat’s own checkout only when its folder has none', async () => {
    const chat = (files: string[]) =>
      findChatFile('a.ts', '/repo/web', worker(files), all('/repo'))
    const files = ['/repo/.git', '/repo/ide/a.ts', '/repo/web/b.ts']
    expect(await chat(files)).toBe('/repo/ide/a.ts')
    expect(await chat([...files, '/repo/web/src/a.ts'])).toBe(
      '/repo/web/src/a.ts',
    )
  })

  it('counts a file of another checkout beside one in the chat’s folder', async () => {
    const files = ['/repo/src/a.ts', '/other/.git', '/other/api/a.ts']
    await expect(find('a.ts', files, '/other')).rejects.toThrow(
      'Several files fit: src/a.ts, /other/api/a.ts.',
    )
  })

  it.each([
    ['is in the chat’s folder', '/repo/src/a.ts', '/repo/src/a.ts'],
    // The latest folder could have it too, and nobody knows.
    ['is elsewhere', '/old/a.ts', '/repo/a.ts'],
  ])(
    'is careful when a folder cannot be looked at and the file %s',
    async (_, file, expected) => {
      const disk = worker([file])
      const call: typeof disk = vi.fn(async (id, payload) => {
        const answer = await disk(id, payload)
        const { results } = answer as {
          results?: { path: string; error?: { code: string } }[]
        }
        // It is there, but only its owner may look into it.
        for (const result of results ?? [])
          if (result.path === '/root') result.error = { code: 'C210' }
          else if (result.path.startsWith('/root/'))
            result.error = { code: 'C216' }
        return answer
      })
      const folders = all('/root', '/old')
      expect(await findChatFile('a.ts', '/repo', call, folders)).toBe(expected)
    },
  )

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
