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
      (file) =>
        file.startsWith(root === '/' ? root : `${root}/`) && file.endsWith(end),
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

  it('searches a chat that works in `/` too', async () => {
    const call = worker(['/project/gate.ts', '/etc/hosts'])
    expect(await findChatFile('gate.ts', '/', call)).toBe('/project/gate.ts')
    expect(await findChatFile('etc/hosts', '/', call)).toBe('/etc/hosts')
    expect(JSON.stringify(call.mock.calls)).not.toContain('"//')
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

  it('leaves the choice to the person when several fit', async () => {
    const call = worker(['/repo/a/gate.ts', '/repo/b/gate.ts'])
    await expect(findChatFile('gate.ts', '/repo', call)).rejects.toMatchObject({
      more: false,
      files: ['/repo/a/gate.ts', '/repo/b/gate.ts'],
    })
  })

  it('leaves it to the IDE when nothing fits or nobody can say', async () => {
    expect(await findChatFile('gone.ts', '/repo', worker([]))).toBe(
      '/repo/gone.ts',
    )
    const away = vi.fn().mockRejectedValue(new Error('away'))
    expect(await findChatFile('gate.ts', '/repo', away)).toBe('/repo/gate.ts')
    const cut = worker(['/repo/a/gate.ts'], { truncated: true })
    await expect(findChatFile('gate.ts', '/repo', cut)).rejects.toMatchObject({
      files: ['/repo/a/gate.ts'],
      more: 'here',
    })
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
  /** The file it opens, or those of its menu: one alone when it may not be
      the only one. */
  const orChoice = (found: Promise<string>) =>
    found.catch((error) => error.files)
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
    await expect(find('a.ts', deeper, '/other')).rejects.toMatchObject({
      more: false,
      files: ['/other/a.ts', '/repo/server/a.ts'],
    })
    const copies = ['/new/a.ts', '/old/a.ts']
    await expect(find('a.ts', copies, '/new', '/old')).rejects.toMatchObject({
      more: false,
      files: ['/new/a.ts', '/old/a.ts'],
    })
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

  it.each<[string, unknown, string | string[]]>([
    ['fails', new Error('too slow'), '/repo/a.ts'],
    [
      'is cut off with nothing',
      { path_matches: [], truncated: true },
      ['/other/a.ts'],
    ],
  ])(
    'opens nothing from elsewhere when the search in the chat’s folder %s',
    async (_, answer, expected) => {
      const disk = worker(['/other/a.ts'])
      const call: typeof disk = vi.fn(async (id, payload) => {
        if (!payload.fs_scope) return disk(id, payload)
        if (answer instanceof Error) throw answer
        return answer as Awaited<ReturnType<typeof disk>>
      })
      const found = findChatFile('a.ts', '/repo', call, all('/other'))
      expect(await orChoice(found)).toEqual(expected)
    },
  )

  it('counts what is in another checkout, not only the first hit', async () => {
    const files = ['/old/a.ts', '/new/.git', '/new/api/a.ts']
    await expect(find('a.ts', files, '/new', '/old')).rejects.toMatchObject({
      more: false,
      files: ['/new/api/a.ts', '/old/a.ts'],
    })
  })

  it('names those of the checkout it works in too, and first', async () => {
    const files = ['/repo/a/x.ts', '/repo/b/x.ts', '/new/.git', '/new/api/x.ts']
    await expect(find('x.ts', files, '/new', '/repo/b')).rejects.toMatchObject({
      files: ['/new/api/x.ts', '/repo/b/x.ts', '/repo/a/x.ts'],
      more: false,
    })
  })

  it('names the checkout it works in first, also outside the folder it is in', async () => {
    const files = ['/wt/.git', '/wt/web/b.ts', '/wt/x.ts', '/repo/a/x.ts']
    await expect(find('x.ts', files, '/wt/web')).rejects.toMatchObject({
      files: ['/wt/x.ts', '/repo/a/x.ts'],
    })
  })

  it('names eight, and says that there are more', async () => {
    const files = Array.from({ length: 12 }, (_, i) => `/repo/${i}/x.ts`)
    // As the disk has them: 1, 10, 11, 2.
    const onDisk = [...files].sort()
    const { files: named, more } = await find('x.ts', onDisk).catch((e) => e)
    expect([named, more]).toEqual([files.slice(0, 8), 'here'])
    const few = findChatFile(
      'x.ts',
      '/repo',
      worker(files.slice(0, 2), { truncated: true }),
    )
    await expect(few).rejects.toMatchObject({ more: 'here' })
  })

  it('names the path just as it was written before the others', async () => {
    const deeper = Array.from({ length: 9 }, (_, i) => `/repo/a/${i}/src/x.ts`)
    const disk = worker([...deeper, '/repo/src/x.ts'])
    const found = findChatFile('src/x.ts', '/repo/a', disk, all('/repo'))
    await expect(found).rejects.toMatchObject({
      files: ['/repo/src/x.ts', ...deeper.slice(0, 7)],
      more: 'here',
    })
  })

  it('names it first in the chat’s checkout too, where no command went', async () => {
    const others = Array.from({ length: 9 }, (_, i) => `/repo/a/${i}/src/x.ts`)
    const disk = worker([
      '/other/.git',
      '/other/b.ts',
      '/repo/.git',
      '/repo/web/b.ts',
      ...others,
      '/repo/src/x.ts',
    ])
    const found = findChatFile('src/x.ts', '/repo/web', disk, all('/other'))
    await expect(found).rejects.toMatchObject({
      files: ['/repo/src/x.ts', ...others.slice(0, 7)],
      more: 'elsewhere',
    })
  })

  it('says when the others are only elsewhere', async () => {
    const there = Array.from({ length: 9 }, (_, i) => `/new/${i}/x.ts`)
    const files = ['/new/.git', ...there]
    await expect(find('x.ts', files, '/new')).rejects.toMatchObject({
      files: there.slice(0, 8),
      more: 'elsewhere',
    })
  })

  it('names where the agent was last, also when the search is cut off before it', async () => {
    const files = [
      ...Array.from({ length: 60 }, (_, i) => `/repo/a${i}/x.ts`),
      '/repo/z/deep/x.ts',
    ]
    const disk = worker(files)
    const call: typeof disk = vi.fn(async (id, payload) => {
      const answer = (await disk(id, payload)) as {
        path_matches?: unknown[]
      }
      const { path_matches: all } = answer
      if (!all) return answer as Awaited<ReturnType<typeof disk>>
      return {
        path_matches: all.slice(0, payload.max_matches as number),
        truncated: all.length > (payload.max_matches as number),
      } as Awaited<ReturnType<typeof disk>>
    })
    // The chat's own folder tells nothing about where.
    const found = findChatFile('x.ts', '/repo', call, all('/repo', '/repo/z'))
    const { files: named, more } = await found.catch((error) => error)
    expect([named[0], more]).toEqual(['/repo/z/deep/x.ts', 'here'])
  })

  it('leaves the choice open when the search is cut off after one', async () => {
    const disk = worker(['/other/a.ts', '/repo/src/a.ts'], { truncated: true })
    const found = findChatFile('a.ts', '/repo', disk, all('/other'))
    await expect(found).rejects.toMatchObject({
      files: ['/other/a.ts', '/repo/src/a.ts'],
      more: 'here',
    })
  })

  it.each([
    ['is in the chat’s folder', '/repo/src/a.ts', '/repo/src/a.ts'],
    ['is elsewhere', '/old/a.ts', ['/old/a.ts']],
  ])(
    'is careful when the IDE may not read a folder and the file %s',
    async (_, file, expected) => {
      const disk = worker([file])
      const call: typeof disk = vi.fn(async (id, payload) => {
        if (!JSON.stringify(payload).includes('/shut')) return disk(id, payload)
        throw new Error('handler error: {"code":"C215","message":"no"}')
      })
      const found = findChatFile('a.ts', '/repo', call, all('/shut', '/old'))
      expect(await orChoice(found)).toEqual(expected)
    },
  )

  it.each([
    ['is in the chat’s folder', '/repo/src/a.ts', '/repo/src/a.ts'],
    ['is elsewhere', '/old/a.ts', ['/old/a.ts']],
  ])(
    'is careful when not all folders are known and the file %s',
    async (_, file, expected) => {
      const some = async () => ({
        folders: ['/old'],
        former: [],
        complete: false,
      })
      const found = findChatFile('a.ts', '/repo', worker([file]), some)
      expect(await orChoice(found)).toEqual(expected)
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
    await expect(found).rejects.toMatchObject({
      files: [`${folder}/x/a.ts`, '/m/web/src/a.ts'],
    })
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
    await expect(find('a.ts', files, '/other')).rejects.toMatchObject({
      more: false,
      files: ['/other/api/a.ts', '/repo/src/a.ts'],
    })
  })

  it.each([
    ['is in the chat’s folder', '/repo/src/a.ts', '/repo/src/a.ts'],
    // The latest folder could have it too, and nobody knows.
    ['is elsewhere', '/old/a.ts', ['/old/a.ts']],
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
      const found = findChatFile('a.ts', '/repo', call, folders)
      expect(await orChoice(found)).toEqual(expected)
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

  it('takes `./` to say where in a folder, and never searches for it', async () => {
    const away = worker(['/repo/src/gate.ts'])
    expect(await findChatFile('./gate.ts', '/repo', away)).toBe(
      '/repo/./gate.ts',
    )
    expect(await find('./gate.ts', ['/repo/gate.ts', '/new/gate.ts'])).toBe(
      '/repo/gate.ts',
    )
    const other = ['/new/gate.ts', '/new/src/gate.ts', '/repo/src/gate.ts']
    expect(await find('./gate.ts', other, '/new')).toBe('/new/gate.ts')
    const call = worker(['/repo/gate.ts'])
    for (const path of ['../gate.ts', './../gate.ts'])
      expect(await findChatFile(path, '/repo/web', call)).toBe(
        `/repo/web/${path}`,
      )
    expect(call).not.toHaveBeenCalled()
  })

  describe('a sub-agent’s folder', () => {
    const findWith = (
      path: string,
      files: string[],
      subAgents: string[],
      { folder = '/repo', worked = all(), complete = true } = {},
    ) =>
      orChoice(
        findChatFile(path, folder, worker(files), worked, async () => ({
          folders: subAgents,
          complete,
        })),
      )

    it('is where a file is that only the sub-agent has', async () => {
      const files = ['/wt/.git', '/wt/docs/notes.md', '/repo/a.ts']
      expect(await findWith('docs/notes.md', files, ['/wt'])).toBe(files[1])
      expect(await findWith('./docs/notes.md', files, ['/wt'])).toBe(files[1])
      // Its folder is gone.
      expect(await findWith('docs/notes.md', files, ['/wt/web'])).toBe(
        '/repo/docs/notes.md',
      )
      // It stood in a package of its worktree.
      const inWeb = [...files, '/wt/web/x.ts']
      expect(await findWith('notes.md', inWeb, ['/wt/web'])).toBe(files[1])
    })

    it('never wins over a file anywhere else', async () => {
      const wt = ['/wt/.git', '/wt/a.ts', '/wt/web/b.ts']
      // In the chat's folder, as written or below.
      const here = [...wt, '/repo/a.ts', '/repo/web/b.ts']
      expect(await findWith('a.ts', here, ['/wt'])).toBe('/repo/a.ts')
      expect(await findWith('b.ts', here, ['/wt'])).toBe('/repo/web/b.ts')
      // In the rest of the chat's own checkout, where no command went.
      const checkout = [...wt, '/repo/.git', '/repo/a.ts', '/repo/web/c.ts']
      for (const path of ['a.ts', './a.ts'])
        expect(
          await findWith(path, checkout, ['/wt'], { folder: '/repo/web' }),
        ).toBe('/repo/a.ts')
      // Where the chat's own agent went.
      const went = [...wt, '/new/a.ts']
      expect(
        await findWith('a.ts', went, ['/wt'], { worked: all('/new') }),
      ).toBe('/new/a.ts')
    })

    it('leaves the choice to the person when two sub-agents have one', async () => {
      const files = ['/one/.git', '/one/n.md', '/two/.git', '/two/n.md']
      expect(await findWith('n.md', files, ['/two', '/one'])).toEqual([
        '/two/n.md',
        '/one/n.md',
      ])
      const more = { complete: false }
      expect(await findWith('n.md', files.slice(0, 2), ['/one'], more)).toEqual(
        ['/one/n.md'],
      )
    })

    it('is asked for only when the chat’s folder has none', async () => {
      const subAgents = vi.fn().mockRejectedValue(new Error('away'))
      const disk = worker(['/repo/src/b.ts'])
      const click = (path: string) =>
        findChatFile(path, '/repo', disk, all(), subAgents)
      expect(await click('b.ts')).toBe('/repo/src/b.ts')
      expect(subAgents).not.toHaveBeenCalled()
      expect(await click('c.ts')).toBe('/repo/c.ts')
      expect(subAgents).toHaveBeenCalledOnce()
    })
  })
})
