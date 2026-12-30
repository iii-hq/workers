import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  commitCommands,
  discardStep,
  git,
  gitCommitChanges,
  gitDiscard,
  gitFileAtRef,
  gitIgnore,
  gitLocalPatch,
  gitPush,
  gitRestoreFrom,
  gitStashApply,
  gitStashClear,
  gitStashPush,
  gitTags,
  gitUnstage,
  ignorePattern,
  isIndexLocked,
  LOCK_RETRY_DELAYS_MS,
  PATCH_UNVERSIONED_LIMIT,
  stashPushArgs,
  statusLetter,
  withIgnored,
} from '../git-actions'
import { logArgs } from '../git-log-window'

function reply(
  overrides: Partial<{ exit_code: number | null; stdout: string; stderr: string; stdout_truncated: boolean }> = {},
) {
  return {
    exit_code: 0,
    stdout: '',
    stderr: '',
    timed_out: false,
    stdout_truncated: false,
    stderr_truncated: false,
    ...overrides,
  }
}

function hostWith(...responses: unknown[]) {
  const calls: unknown[] = []
  const call = vi.fn(async (_fn: string, payload: unknown) => {
    // The look for files with a filter after each write finds none.
    if ((payload as { args?: string[] }).args?.includes(':(top,exclude,attr:!filter)')) return reply()
    calls.push(payload)
    const next = responses.shift()
    if (next instanceof Error) throw next
    if (next === undefined) throw new Error('unexpected call')
    return next
  })
  return { host: { iii: { call } } as unknown as Parameters<typeof gitTags>[0], calls, call }
}

describe('git', () => {
  const sent = async (args: string[]) => {
    const { host, calls } = hostWith(reply())
    await git(host, '/r', args)
    return (calls[0] as { args: string[] }).args
  }

  it('every read carries --no-optional-locks and no write does', async () => {
    const flag = '--no-optional-locks'
    for (const args of [
      ['check-attr', '-z', '--stdin', 'merge'],
      ['diff', '--cached', '--quiet'],
      ['diff-tree', '-r', 'abc'],
      ['for-each-ref', 'refs/tags'],
      ['log', '-1', '--format=%G?', 'abc'],
      ['ls-files', '--stage', '-z'],
      ['ls-tree', 'HEAD'],
      ['merge-base', 'a', 'b'],
      ['reflog', '-n', '300', 'HEAD'],
      ['rev-list', '--count', 'a..b'],
      ['rev-parse', 'HEAD'],
      ['show', 'HEAD:./a.ts'],
      // Settings of its own come before the subcommand.
      logArgs({ paths: ['a.ts'] }, 0, 10),
    ]) {
      expect(await sent(args)).toEqual([flag, ...args])
      expect(await sent([flag, ...args])).toEqual([flag, ...args])
    }
    for (const args of [
      ['add', '-A', '--', '.'],
      ['commit', '-q', '-m', 'log'],
      ['restore', '--staged', '--', 'show'],
      ['rebase', 'main'],
      ['push'],
      // It makes the tree of a merge somebody asked for.
      ['merge-tree', '--write-tree', 'main', 'x'],
      ['-c', 'status.showUntrackedFiles=normal', 'worktree', 'remove', '/r.x'],
    ]) {
      expect(await sent(args)).toEqual(args)
    }
  })
})

describe('discardStep', () => {
  it('deletes untracked, unstages-then-deletes added, restores the rest', () => {
    expect(discardStep({ path: 'n.ts', status: 'untracked', staged: false })).toEqual({ kind: 'delete', path: 'n.ts' })
    expect(discardStep({ path: 'n.ts', status: 'added', staged: true })).toEqual({
      kind: 'unstage-delete',
      path: 'n.ts',
    })
    expect(discardStep({ path: 'b.ts', status: 'renamed', staged: true, from: 'a.ts' })).toEqual({
      kind: 'restore-rename',
      from: 'a.ts',
      path: 'b.ts',
    })
    expect(discardStep({ path: 'm.ts', status: 'modified', staged: false })).toEqual({ kind: 'restore', path: 'm.ts' })
  })
})

describe('gitDiscard', () => {
  it('restores tracked files from HEAD and, when the batch fails, reports per-file failures', async () => {
    const { host, calls } = hostWith(
      reply({ exit_code: 1, stderr: 'error: pathspec nope' }),
      reply(),
      reply({ exit_code: 1, stderr: 'error: pathspec nope' }),
    )
    const results = await gitDiscard(host, '/r', [
      { path: 'a.ts', status: 'modified', staged: false },
      { path: 'nope.ts', status: 'deleted', staged: false },
    ])
    expect(results).toEqual([
      { path: 'a.ts', error: null },
      { path: 'nope.ts', error: 'error: pathspec nope' },
    ])
    expect(calls.map((call) => (call as { args: string[] }).args.slice(5))).toEqual([
      [':(literal)a.ts', ':(literal)nope.ts'],
      [':(literal)a.ts'],
      [':(literal)nope.ts'],
    ])
    expect(calls[1]).toMatchObject({
      command: 'git',
      args: ['restore', '--source=HEAD', '--staged', '--worktree', '--', ':(literal)a.ts'],
      cwd: '/r',
    })
  })

  it('discards many files in one call per step, in each change’s order', async () => {
    const { host, calls } = hostWith(reply(), reply(), {
      results: [{ success: true }, { success: false, error: { code: 'io', message: 'busy' } }, { success: true }],
    })
    const results = await gitDiscard(host, '/r', [
      { path: 'm.ts', status: 'modified', staged: false },
      { path: 'new.ts', status: 'untracked', staged: false },
      { path: 'add.ts', status: 'added', staged: true },
      { path: 'b.ts', status: 'renamed', staged: true, from: 'a.ts' },
    ])
    expect(calls).toHaveLength(3)
    expect((calls[0] as { args: string[] }).args.slice(4)).toEqual(['--', ':(literal)m.ts', ':(literal)a.ts'])
    expect((calls[1] as { args: string[] }).args).toEqual([
      'restore',
      '--staged',
      '--',
      ':(literal)add.ts',
      ':(literal)b.ts',
    ])
    expect(calls[2]).toEqual({ paths: ['/r/new.ts', '/r/add.ts', '/r/b.ts'], recursive: false })
    expect(results).toEqual([
      { path: 'm.ts', error: null },
      { path: 'new.ts', error: null },
      { path: 'add.ts', error: 'busy' },
      { path: 'b.ts', error: null },
    ])
  })

  it('deletes untracked files through coder::delete-file', async () => {
    const { host, call } = hostWith({ results: [{ path: '/r/new.ts', success: true, removed: true }] })
    const results = await gitDiscard(host, '/r', [{ path: 'new.ts', status: 'untracked', staged: false }])
    expect(results[0].error).toBeNull()
    expect(call).toHaveBeenCalledWith('coder::delete-file', { paths: ['/r/new.ts'], recursive: false })
  })

  it('reports a failed call by its handler message', async () => {
    const { host, call } = hostWith()
    // The bus rejects with the handler's error body, not an Error.
    call.mockRejectedValueOnce({ message: 'handler error: {"code":"C210","message":"path escapes the root"}' })
    const results = await gitDiscard(host, '/r', [{ path: 'new.ts', status: 'untracked', staged: false }])
    expect(results).toEqual([{ path: 'new.ts', error: 'C210: path escapes the root' }])
  })
})

describe('gitUnstage', () => {
  it('falls back to rm --cached when restore --staged fails (unborn HEAD)', async () => {
    const { host, calls } = hostWith(reply({ exit_code: 128, stderr: 'fatal: could not resolve HEAD' }), reply())
    await gitUnstage(host, '/r', ['a.ts'])
    expect((calls[1] as { args: string[] }).args).toEqual(['rm', '-q', '--cached', '-r', '--', ':(literal)a.ts'])
  })
})

describe('gitTags / gitFileAtRef', () => {
  it('parses tags newest first', async () => {
    const { host } = hostWith(reply({ stdout: 'v2\0bbbb\nv1\0aaaa\n' }))
    expect(await gitTags(host, '/r')).toEqual([
      { name: 'v2', sha: 'bbbb' },
      { name: 'v1', sha: 'aaaa' },
    ])
  })

  it('reads a file at a ref, treating a missing path as null and a bad ref as an error', async () => {
    const { host } = hostWith(
      reply({ stdout: 'body' }),
      reply({ exit_code: 128, stderr: "fatal: path 'x' exists on disk, but not in 'v1'" }),
      reply({ exit_code: 128, stderr: 'fatal: invalid object name zzz' }),
    )
    expect(await gitFileAtRef(host, '/r', 'v1', 'a.ts')).toBe('body')
    expect(await gitFileAtRef(host, '/r', 'v1', 'x')).toBeNull()
    await expect(gitFileAtRef(host, '/r', 'zzz', 'a.ts')).rejects.toThrow('unknown revision: zzz')
  })

  it('maps statuses to VS Code letters', () => {
    expect(['added', 'deleted', 'modified', 'renamed', 'untracked'].map((s) => statusLetter(s as never))).toEqual([
      'A',
      'D',
      'M',
      'R',
      'U',
    ])
  })
})

describe('commitCommands', () => {
  const base = {
    message: '  fix: a  ',
    paths: ['a.ts', 'new.md'],
    amend: false,
    signOff: false,
    noVerify: false,
    author: '',
  }

  it('adds the ticked paths, then commits exactly those paths', () => {
    expect(commitCommands(base)).toEqual([
      ['add', '-A', '--', ':(literal)a.ts', ':(literal)new.md'],
      ['commit', '-q', '-m', 'fix: a', '--', ':(literal)a.ts', ':(literal)new.md'],
    ])
  })

  it('carries amend, sign-off, --no-verify and the author', () => {
    const [, commit] = commitCommands({ ...base, amend: true, signOff: true, noVerify: true, author: ' Ana <a@x.io> ' })
    expect(commit).toEqual([
      'commit',
      '-q',
      '--amend',
      '--signoff',
      '--no-verify',
      '--author=Ana <a@x.io>',
      '-m',
      'fix: a',
      '--',
      ':(literal)a.ts',
      ':(literal)new.md',
    ])
  })

  it('amends only the message when nothing is ticked, and refuses an empty commit', () => {
    expect(commitCommands({ ...base, paths: [], amend: true })).toEqual([
      ['commit', '-q', '--amend', '--only', '-m', 'fix: a'],
    ])
    expect(() => commitCommands({ ...base, paths: [] })).toThrow('select the changes')
    expect(() => commitCommands({ ...base, message: '  ' })).toThrow('message is required')
  })
})

describe('gitDiscard keepAdded', () => {
  it('only un-adds an added file when told to keep local copies', async () => {
    const { host, calls } = hostWith(reply())
    const results = await gitDiscard(host, '/r', [{ path: 'n.ts', status: 'added', staged: true }], { keepAdded: true })
    expect(results).toEqual([{ path: 'n.ts', error: null }])
    expect(calls).toEqual([expect.objectContaining({ args: ['restore', '--staged', '--', ':(literal)n.ts'] })])
  })
})

describe('gitPush', () => {
  it('sets an upstream on origin when the branch has none', async () => {
    const { host, calls } = hostWith(
      reply({ exit_code: 128, stderr: 'fatal: The current branch feat has no upstream branch.' }),
      reply(),
    )
    await gitPush(host, '/r')
    expect(calls.map((call) => (call as { args: string[] }).args)).toEqual([
      ['push'],
      ['push', '--set-upstream', 'origin', 'HEAD'],
    ])
  })

  it('reports any other push failure', async () => {
    const { host } = hostWith(reply({ exit_code: 1, stderr: 'rejected: non-fast-forward' }))
    await expect(gitPush(host, '/r')).rejects.toThrow('non-fast-forward')
  })
})

describe('stashPushArgs', () => {
  it('stashes the whole tree, or only the given paths', () => {
    expect(stashPushArgs({ message: '', includeUntracked: false })).toEqual(['stash', 'push'])
    expect(stashPushArgs({ message: ' wip ', includeUntracked: true, paths: ['a.ts', 'new.md'] })).toEqual([
      'stash',
      'push',
      '--include-untracked',
      '-m',
      'wip',
      '--',
      ':(literal)a.ts',
      ':(literal)new.md',
    ])
  })
})

/** What a commit of `a.ts` reads first: nothing unmerged, no merge,
    cherry-pick or revert under way, git knows the file, and it is not in the
    index yet. */
const noConflict = () => [
  reply(),
  reply({ exit_code: 1 }),
  reply({ exit_code: 1 }),
  reply({ exit_code: 1 }),
  reply({ stdout: 'a.ts\0' }),
  reply({ stdout: '\n' }),
  reply(),
  reply({ stdout: 'abc1234\n' }),
]

describe('index lock failures', () => {
  it("names a held index lock instead of git's bare error", async () => {
    expect(isIndexLocked('error: could not write index')).toBe(true)
    expect(isIndexLocked("fatal: Unable to create '/r/.git/index.lock': File exists.")).toBe(true)
    expect(isIndexLocked('rejected: non-fast-forward')).toBe(false)
    const { host } = hostWith(reply({ exit_code: 1, stderr: 'error: could not write index' }))
    await expect(gitPush(host, '/r')).rejects.toThrow('another git process kept this repository locked')
  })
})

describe('retrying a held index lock', () => {
  afterEach(() => vi.useRealTimers())
  const locked = () => reply({ exit_code: 128, stderr: "fatal: Unable to create '/r/.git/index.lock': File exists." })
  const commit = { message: 'fix: a', paths: ['a.ts'], amend: false, signOff: false, noVerify: false, author: '' }

  it('waits and runs the command again until the lock is free', async () => {
    vi.useFakeTimers()
    const { host, calls } = hostWith(
      ...noConflict(),
      locked(),
      locked(),
      reply(),
      reply(),
      reply({ stdout: 'abc1234\n' }),
    )
    const done = gitCommitChanges(host, '/r', commit)
    await vi.runAllTimersAsync()
    await expect(done).resolves.toBe('abc1234')
    expect(calls.slice(noConflict().length).map((call) => (call as { args: string[] }).args[0])).toEqual([
      'add',
      'add',
      'add',
      'commit',
      '--no-optional-locks',
    ])
  })

  it('gives up after the last wait, saying the repository stayed locked', async () => {
    vi.useFakeTimers()
    const { host, calls } = hostWith(
      ...noConflict(),
      ...Array.from({ length: LOCK_RETRY_DELAYS_MS.length + 1 }, locked),
      reply({ stdout: 'abc1234\n' }), // HEAD has not moved
      reply(), // and nothing was staged: there is nothing to put back
    )
    const done = gitCommitChanges(host, '/r', commit)
    const outcome = expect(done).rejects.toThrow('kept this repository locked')
    await vi.runAllTimersAsync()
    await outcome
    expect(calls).toHaveLength(noConflict().length + LOCK_RETRY_DELAYS_MS.length + 3)
  })

  it('says that files may still be staged when there were too many to note', async () => {
    const tooMany = noConflict().map((answer, at) => (at === 6 ? reply({ stdout_truncated: true }) : answer))
    const { host, calls } = hostWith(
      ...tooMany,
      reply(), // git add
      reply({ exit_code: 1, stderr: 'nobody goes by that name' }),
      reply({ stdout: 'abc1234\n' }), // HEAD has not moved
    )
    await expect(gitCommitChanges(host, '/r', commit)).rejects.toThrow(
      'nobody goes by that name (and the ticked files may still be staged: too many files are ticked to put them back)',
    )
    expect(calls).toHaveLength(tooMany.length + 3)
  })

  it('says so too when a file that became a folder could be among more than git listed', async () => {
    const { host } = hostWith(
      ...noConflict().slice(0, 4),
      reply({ stdout: 'd/a.ts\0' }), // git knows the file
      reply({ stdout: 'd/b.ts\0', stdout_truncated: true }), // changed files in `d`, or `d` itself
      reply({ stdout: '\n' }),
      reply({ stdout: 'abc1234\n' }),
      reply(), // git add
      reply({ exit_code: 1, stderr: 'nobody goes by that name' }),
      reply({ stdout: 'abc1234\n' }), // HEAD has not moved
    )
    await expect(gitCommitChanges(host, '/r', { ...commit, paths: ['d/a.ts'] })).rejects.toThrow(
      'nobody goes by that name (and the ticked files may still be staged: too many files are ticked to put them back)',
    )
  })

  it('stashes again only while no new stash entry exists', async () => {
    vi.useFakeTimers()
    const tip = (sha: string) => reply({ stdout: `${sha}\n` })
    // tip before, locked push, tip unchanged → retry, push succeeds.
    const ok = hostWith(tip('s1'), locked(), tip('s1'), reply({ stdout: 'Saved working directory' }))
    const first = gitStashPush(ok.host, '/r', { message: 'm', includeUntracked: false, paths: ['a.ts'] })
    await vi.runAllTimersAsync()
    await expect(first).resolves.toBeUndefined()
    expect(ok.calls).toHaveLength(4)
    // tip before, locked push, tip moved → the stash got stored: no second push.
    const moved = hostWith(tip('s1'), locked(), tip('s2'))
    const second = gitStashPush(moved.host, '/r', { message: 'm', includeUntracked: false, paths: ['a.ts'] })
    const outcome = expect(second).rejects.toThrow('kept this repository locked')
    await vi.runAllTimersAsync()
    await outcome
    expect(moved.calls).toHaveLength(3)
  })
})

describe('gitRestoreFrom', () => {
  it('restores a path the index or the commit knows, from the top', async () => {
    const { host, calls } = hostWith(reply({ stdout: '/r\n' }), reply({ stdout: 'src/b.ts\0' }), reply())
    await gitRestoreFrom(host, '/r/sub', 'abc1234', ['src/b.ts'])
    expect(calls.map((call) => (call as { args: string[]; cwd: string }).args)).toEqual([
      ['--no-optional-locks', 'rev-parse', '--show-toplevel'],
      ['--no-optional-locks', 'ls-files', '-z', '--with-tree=abc1234', '--', ':(top,literal)src/b.ts'],
      ['restore', '--source=abc1234', '--worktree', '--', ':(top,literal)src/b.ts'],
    ])
    expect(calls[2]).toMatchObject({ cwd: '/r' })
  })

  it('says a path neither knows is left as is, rather than reporting a restore', async () => {
    // The commit deleted it and it was made again since, never added.
    const { host, calls } = hostWith(reply({ stdout: '/r\n' }), reply(), reply({ stdout: 'src/D.ts\0' }))
    await expect(gitRestoreFrom(host, '/r', 'abc1234', ['src/D.ts'])).rejects.toThrow('D.ts is not tracked: left as is')
    expect(calls).toHaveLength(3)
  })

  it('has nothing to do for a path the commit deleted and the working tree has not', async () => {
    const { host, calls } = hostWith(reply({ stdout: '/r\n' }), reply(), reply())
    await gitRestoreFrom(host, '/r', 'abc1234', ['src/D.ts'])
    expect(calls.map((call) => (call as { args: string[] }).args[1])).toEqual(['rev-parse', 'ls-files', 'ls-files'])
  })
})

describe('unstash', () => {
  it('reinstates the index only when asked', async () => {
    const { host, calls } = hostWith(reply(), reply())
    await gitStashApply(host, '/r', 'stash@{0}', false)
    await gitStashApply(host, '/r', 'stash@{1}', true, true)
    expect(calls.map((call) => (call as { args: string[] }).args)).toEqual([
      ['stash', 'apply', 'stash@{0}'],
      ['stash', 'pop', '--index', 'stash@{1}'],
    ])
  })

  it('drops every stash at once', async () => {
    const { host, calls } = hostWith(reply())
    await gitStashClear(host, '/r')
    expect(calls).toEqual([expect.objectContaining({ args: ['stash', 'clear'], cwd: '/r' })])
  })
})

describe('a patch of local changes', () => {
  /** What `git check-attr -z filter` prints for `paths` when none has one. */
  const noFilter = (...paths: string[]) =>
    reply({ stdout: paths.map((path) => `${path}\0filter\0unspecified\0`).join('') })

  it('joins the tracked diff against HEAD and each unversioned file whole, root-relative', async () => {
    const tracked = 'diff --git a/a.ts b/a.ts\n-old\n+new\n'
    const added = 'diff --git a/new.md b/new.md\nnew file mode 100644\n+hi\n'
    // `git diff --no-index` exits 1 when the files differ.
    const { host, calls } = hostWith(
      noFilter('a.ts', 'new.md'),
      reply({ stdout: tracked }),
      reply({ exit_code: 1, stdout: added }),
    )
    await expect(gitLocalPatch(host, '/r', ['a.ts'], ['new.md'])).resolves.toBe(tracked + added)
    const args = calls.map((call) => (call as { args: string[] }).args)
    expect(args[1]).toEqual(expect.arrayContaining(['diff', 'HEAD', '--relative', '--binary', '--', ':(literal)a.ts']))
    expect(args[2]).toEqual(expect.arrayContaining(['diff', '--no-index', '--binary', '--', '/dev/null', 'new.md']))
  })

  it("says why it can't, rather than handing back an empty or cut patch", async () => {
    const patch = (answer: ReturnType<typeof reply>, tracked: string[], untracked: string[]) =>
      gitLocalPatch(hostWith(noFilter(...tracked, ...untracked), answer).host, '/r', tracked, untracked)
    await expect(patch(reply(), ['a.ts'], [])).rejects.toThrow('no changes')
    await expect(patch(reply({ exit_code: 1, stdout: 'x', stdout_truncated: true }), [], ['big.bin'])).rejects.toThrow(
      'too large',
    )
    await expect(patch(reply({ exit_code: 128, stderr: 'fatal: could not open' }), [], ['x'])).rejects.toThrow(
      'fatal: could not open',
    )
    const many = Array.from({ length: PATCH_UNVERSIONED_LIMIT + 1 }, (_, index) => `f${index}`)
    await expect(gitLocalPatch(hostWith().host, '/r', [], many)).rejects.toThrow('too many')
  })
})

describe('.gitignore', () => {
  it('anchors each path and escapes what git would read as a pattern', () => {
    expect(ignorePattern('dist/')).toBe('/dist/')
    expect(ignorePattern('a [1]*?.txt')).toBe('/a \\[1\\]\\*\\?.txt')
    expect(ignorePattern('#notes ')).toBe('/#notes\\ ')
  })

  it('adds only the lines it does not list yet, after a final newline', () => {
    expect(withIgnored('', ['out/'])).toEqual({ content: '/out/\n', added: 1 })
    expect(withIgnored('node_modules\n/out/', ['out/', 'a.log', 'a.log'])).toEqual({
      content: 'node_modules\n/out/\n/a.log\n',
      added: 1,
    })
    expect(withIgnored('/a.log\r\n', ['a.log'])).toBeNull()
  })

  it('keeps the line endings of a CRLF file', () => {
    expect(withIgnored('node_modules\r\n', ['out/'])).toEqual({ content: 'node_modules\r\n/out/\r\n', added: 1 })
    expect(withIgnored('a\r\nb', ['out/', 'c'])).toEqual({ content: 'a\r\nb\r\n/out/\r\n/c\r\n', added: 2 })
  })

  it('creates the file when it is missing and writes against the revision read', async () => {
    // The bus rejects with the handler's error body, not an Error.
    const created = hostWith({ results: [{ path: '/r/.gitignore', success: true, bytes_written: 6 }] })
    created.call.mockRejectedValueOnce({
      message: 'handler error: {"code":"C211","message":"/r/.gitignore: not found or not accessible."}',
    })
    await expect(gitIgnore(created.host, '/r', ['out/'])).resolves.toBe(1)
    expect(created.calls[0]).toEqual({ files: [{ path: '/r/.gitignore', content: '/out/\n', overwrite: true }] })

    const edited = hostWith(
      { content: 'x\n', mode: 0o644, revision: 'r1' },
      { results: [{ path: '/r/.gitignore', success: true, bytes_written: 9 }] },
    )
    await expect(gitIgnore(edited.host, '/r', ['y'])).resolves.toBe(1)
    expect(edited.calls[1]).toEqual({
      files: [{ path: '/r/.gitignore', content: 'x\n/y\n', overwrite: true, mode: '0644', expected_revision: 'r1' }],
    })
  })

  it('leaves the file alone when it lists them all, and fails on any other read error', async () => {
    const listed = hostWith({ content: '/y\n', revision: 'r1' })
    await expect(gitIgnore(listed.host, '/r', ['y'])).resolves.toBe(0)
    expect(listed.calls).toHaveLength(1)
    await expect(gitIgnore(hostWith(new Error('permission denied')).host, '/r', ['y'])).rejects.toThrow('permission')
  })

  it('never writes over a file it could not read whole as text', async () => {
    // Writing the partial or mangled content back would lose the rest; a
    // write would also hit the empty queue and fail as an unexpected call.
    for (const read of [
      { content: 'a\n', more_lines: true },
      { content: 'a\n', is_utf8: false },
    ]) {
      const { host, calls } = hostWith(read)
      await expect(gitIgnore(host, '/r', ['y'])).rejects.toThrow('.gitignore is too large or not text')
      expect(calls).toHaveLength(1)
    }
  })

  it('fails with the error of a write the worker refused', async () => {
    const { host } = hostWith(
      { content: 'a\n', revision: 'r1' },
      {
        results: [
          {
            path: '/r/.gitignore',
            success: false,
            bytes_written: 0,
            error: { code: 'C2xx', message: 'revision mismatch' },
          },
        ],
      },
    )
    await expect(gitIgnore(host, '/r', ['y'])).rejects.toThrow('revision mismatch')
  })
})
