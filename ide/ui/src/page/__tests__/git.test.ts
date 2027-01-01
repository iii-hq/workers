import { describe, expect, it, vi } from 'vitest'
import {
  gitChanges,
  gitHeadBaseline,
  gitComparison,
  gitReadSource,
  gitRecentCommits,
  gitRefs,
  gitUncommittedFrom,
  IN_ENGLISH,
  parseBranchHeader,
} from '../git'

interface ExecReply {
  exit_code: number | null
  stdout: string
  stderr: string
  timed_out: boolean
  stdout_truncated: boolean
  stderr_truncated: boolean
}

function reply(overrides: Partial<ExecReply> = {}): ExecReply {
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

function mockedHost(...responses: Array<unknown | Error>) {
  const call = vi.fn(async () => {
    const next = responses.shift()
    if (next instanceof Error) throw next
    if (next === undefined) throw new Error('unexpected shell::exec call')
    return next
  })
  return {
    host: { iii: { call } } as unknown as Parameters<typeof gitComparison>[0],
    call,
  }
}

function repoHost(status: string, prefix = '', ...afterStatus: unknown[]) {
  return mockedHost(reply({ stdout: `true\n${prefix}` }), reply({ stdout: status }), ...afterStatus)
}

function uncommittedHost(
  status: string,
  diff: string,
  prefix = '',
  ...afterDiff: unknown[]
) {
  return repoHost(
    status,
    prefix,
    reply({ stdout: `${'a'.repeat(40)}\n` }),
    reply({ stdout: diff }),
    ...afterDiff,
  )
}

describe('gitComparison', () => {
  it('compares HEAD to the worktree, retaining both status columns and rename origin', async () => {
    const status =
      [
        'RM packages/app/src/new.ts',
        'packages/app/src/old.ts',
        '?? packages/app/fresh.ts',
      ].join('\0') + '\0'
    const aggregate =
      ['R090', 'packages/app/src/old.ts', 'packages/app/src/new.ts'].join('\0') + '\0'
    const { host, call } = uncommittedHost(status, aggregate, 'packages/app/\n')

    const state = await gitComparison(host, '/repo/packages/app', 'uncommitted')

    expect(state).toEqual({
      kind: 'ready',
      scope: 'uncommitted',
      changes: [
        {
          path: 'src/new.ts',
          status: 'modified',
          staged: true,
          x: 'R',
          y: 'M',
          from: 'src/old.ts',
          renameFrom: 'src/old.ts',
          before: { kind: 'head', path: 'src/old.ts' },
          after: { kind: 'worktree', path: 'src/new.ts' },
        },
        {
          path: 'fresh.ts',
          status: 'untracked',
          staged: false,
          x: '?',
          y: '?',
          before: { kind: 'empty' },
          after: { kind: 'worktree', path: 'fresh.ts' },
        },
      ],
    })
    expect(call).toHaveBeenNthCalledWith(2, 'shell::exec', {
      command: 'git',
      args: ['--no-optional-locks', 
        'status',
        '--porcelain=v1',
        '-z',
        '--branch',
        '--no-ahead-behind',
        '--untracked-files=all',
        '--renames',
        '--',
        '.',
      ],
      cwd: '/repo/packages/app',
      timeout_ms: 15_000,
      env: IN_ENGLISH,
    })
  })

  it('omits MM when the worktree restores the exact HEAD content', async () => {
    const { host } = uncommittedHost('MM restored.ts\0', '')

    await expect(gitComparison(host, '/repo', 'uncommitted')).resolves.toEqual({
      kind: 'ready',
      scope: 'uncommitted',
      changes: [],
    })
  })

  it('omits a staged deletion recreated with the exact HEAD bytes', async () => {
    const hash = 'd'.repeat(40)
    const status = ['D  recreated.txt', '?? recreated.txt'].join('\0') + '\0'
    const { host } = uncommittedHost(
      status,
      'D\0recreated.txt\0',
      '',
      reply({ stdout: `${hash}\n` }),
      reply({ stdout: `${hash}\0recreated.txt\0` }),
    )

    await expect(gitComparison(host, '/repo', 'uncommitted')).resolves.toEqual({
      kind: 'ready',
      scope: 'uncommitted',
      changes: [],
    })
  })

  it('compares an unborn repository against an empty tree', async () => {
    const status = ['A  staged.ts', '?? loose.ts', 'AD transient.ts'].join('\0') + '\0'
    const host = repoHost(status, '', reply({ exit_code: 1 }))

    await expect(gitComparison(host.host, '/repo', 'uncommitted')).resolves.toEqual({
      kind: 'ready',
      scope: 'uncommitted',
      changes: [
        {
          path: 'staged.ts',
          status: 'added',
          staged: true,
          x: 'A',
          y: ' ',
          before: { kind: 'empty' },
          after: { kind: 'worktree', path: 'staged.ts' },
        },
        {
          path: 'loose.ts',
          status: 'untracked',
          staged: false,
          x: '?',
          y: '?',
          before: { kind: 'empty' },
          after: { kind: 'worktree', path: 'loose.ts' },
        },
      ],
    })
  })

  it('limits unstaged comparisons to Y-column changes and includes untracked files', async () => {
    const status =
      [
        'M  staged-only.ts',
        ' M modified.ts',
        ' R renamed.ts',
        'old-name.ts',
        '?? new.ts',
      ].join('\0') + '\0'
    const { host } = repoHost(status)

    const state = await gitComparison(host, '/repo', 'unstaged')

    expect(state).toEqual({
      kind: 'ready',
      scope: 'unstaged',
      changes: [
        {
          path: 'modified.ts',
          status: 'modified',
          staged: false,
          x: ' ',
          y: 'M',
          before: { kind: 'index', path: 'modified.ts' },
          after: { kind: 'worktree', path: 'modified.ts' },
        },
        {
          path: 'renamed.ts',
          status: 'renamed',
          staged: false,
          x: ' ',
          y: 'R',
          from: 'old-name.ts',
          renameFrom: 'old-name.ts',
          before: { kind: 'index', path: 'old-name.ts' },
          after: { kind: 'worktree', path: 'renamed.ts' },
        },
        {
          path: 'new.ts',
          status: 'untracked',
          staged: false,
          x: '?',
          y: '?',
          before: { kind: 'empty' },
          after: { kind: 'worktree', path: 'new.ts' },
        },
      ],
    })
  })

  it('limits staged comparisons to X-column changes with HEAD/index sources', async () => {
    const status =
      [
        'R  renamed.ts',
        'old-name.ts',
        'A  added.ts',
        'D  deleted.ts',
        ' M unstaged-only.ts',
        '?? untracked.ts',
      ].join('\0') + '\0'
    const { host } = repoHost(status)

    const state = await gitComparison(host, '/repo', 'staged')

    expect(state).toEqual({
      kind: 'ready',
      scope: 'staged',
      changes: [
        {
          path: 'renamed.ts',
          status: 'renamed',
          staged: true,
          x: 'R',
          y: ' ',
          from: 'old-name.ts',
          renameFrom: 'old-name.ts',
          before: { kind: 'head', path: 'old-name.ts' },
          after: { kind: 'index', path: 'renamed.ts' },
        },
        {
          path: 'added.ts',
          status: 'added',
          staged: true,
          x: 'A',
          y: ' ',
          before: { kind: 'empty' },
          after: { kind: 'index', path: 'added.ts' },
        },
        {
          path: 'deleted.ts',
          status: 'deleted',
          staged: true,
          x: 'D',
          y: ' ',
          before: { kind: 'head', path: 'deleted.ts' },
          after: { kind: 'empty' },
        },
      ],
    })
  })

  it('treats AD as net-zero only across the aggregate uncommitted boundary', async () => {
    const status = 'AD transient.ts\0'

    const uncommitted = uncommittedHost(status, '')
    await expect(gitComparison(uncommitted.host, '/repo', 'uncommitted')).resolves.toEqual({
      kind: 'ready',
      scope: 'uncommitted',
      changes: [],
    })

    const staged = repoHost(status)
    await expect(gitComparison(staged.host, '/repo', 'staged')).resolves.toEqual({
      kind: 'ready',
      scope: 'staged',
      changes: [
        {
          path: 'transient.ts',
          status: 'added',
          staged: true,
          x: 'A',
          y: 'D',
          before: { kind: 'empty' },
          after: { kind: 'index', path: 'transient.ts' },
        },
      ],
    })

    const unstaged = repoHost(status)
    await expect(gitComparison(unstaged.host, '/repo', 'unstaged')).resolves.toEqual({
      kind: 'ready',
      scope: 'unstaged',
      changes: [
        {
          path: 'transient.ts',
          status: 'deleted',
          staged: true,
          x: 'A',
          y: 'D',
          before: { kind: 'index', path: 'transient.ts' },
          after: { kind: 'empty' },
        },
      ],
    })
  })

  it('coalesces a staged deletion and untracked recreation by display path', async () => {
    const status = ['D  recreated.txt', '?? recreated.txt'].join('\0') + '\0'

    const workHash = 'b'.repeat(40)
    const headHash = 'c'.repeat(40)
    const uncommitted = uncommittedHost(
      status,
      'D\0recreated.txt\0',
      '',
      reply({ stdout: `${workHash}\n` }),
      reply({ stdout: `${headHash}\0recreated.txt\0` }),
    )
    await expect(gitComparison(uncommitted.host, '/repo', 'uncommitted')).resolves.toEqual({
      kind: 'ready',
      scope: 'uncommitted',
      changes: [
        {
          path: 'recreated.txt',
          status: 'modified',
          staged: true,
          x: 'D',
          y: '?',
          before: { kind: 'head', path: 'recreated.txt' },
          after: { kind: 'worktree', path: 'recreated.txt' },
        },
      ],
    })

    const unstaged = repoHost(status)
    await expect(gitComparison(unstaged.host, '/repo', 'unstaged')).resolves.toEqual({
      kind: 'ready',
      scope: 'unstaged',
      changes: [
        {
          path: 'recreated.txt',
          status: 'untracked',
          staged: false,
          x: '?',
          y: '?',
          before: { kind: 'empty' },
          after: { kind: 'worktree', path: 'recreated.txt' },
        },
      ],
    })

    const explorer = repoHost(status)
    await expect(gitChanges(explorer.host, '/repo')).resolves.toMatchObject({
      kind: 'ready',
      changes: [
        {
          path: 'recreated.txt',
          status: 'modified',
          staged: true,
        },
      ],
    })
  })

  it('keeps the previous state while the status reads the same', async () => {
    const status = ['MM both.ts', 'A  added.ts', '?? new.ts'].join('\0') + '\0'
    const state = await gitChanges(repoHost(status).host, '/repo')
    if (state.kind !== 'ready') throw new Error(`expected a ready state, got ${state.kind}`)
    expect(state.changes.map((change) => [change.path, change.status, change.staged])).toEqual([
      ['both.ts', 'modified', true],
      ['added.ts', 'added', true],
      ['new.ts', 'untracked', false],
    ])

    // The same answer keeps the previous object; a new one replaces it.
    expect(await gitChanges(repoHost(status).host, '/repo', state)).toBe(state)
    const removed = ['MM both.ts', 'A  added.ts'].join('\0') + '\0'
    const next = await gitChanges(repoHost(removed).host, '/repo', state)
    if (next.kind !== 'ready') throw new Error(`expected a ready state, got ${next.kind}`)
    expect(next).not.toBe(state)
    expect(next.changes.map((change) => change.path)).toEqual(['both.ts', 'added.ts'])

    // Staging the rest of both.ts leaves its change as it was (modified,
    // staged), but not the HEAD → working-copy view: a new object.
    const staged = ['M  both.ts', 'A  added.ts'].join('\0') + '\0'
    const restaged = await gitChanges(repoHost(staged).host, '/repo', next)
    expect(restaged).not.toBe(next)
    // So does a branch switch that leaves every record as it was.
    const onMain = await gitChanges(repoHost(`## main\0${staged}`).host, '/repo', restaged)
    expect(onMain).not.toBe(restaged)
    expect(await gitChanges(repoHost(`## main...origin/main [different]\0${staged}`).host, '/repo', onMain)).toBe(
      onMain,
    )
    expect(await gitChanges(repoHost(`## topic\0${staged}`).host, '/repo', onMain)).not.toBe(onMain)
  })

  it('names the branch from the status header', async () => {
    expect(parseBranchHeader('main')).toBe('main')
    expect(parseBranchHeader('feat/v1.2...origin/feat/v1.2 [ahead 1, behind 2]')).toBe('feat/v1.2')
    expect(parseBranchHeader('main...origin/main [gone]')).toBe('main')
    expect(parseBranchHeader('No commits yet on main')).toBe('main')
    expect(parseBranchHeader('No commits yet on main...origin/main [gone]')).toBe('main')
    expect(parseBranchHeader('Initial commit on trunk')).toBe('trunk')
    // A detached HEAD keeps the header's chip, named as `rev-parse` names it.
    expect(parseBranchHeader('HEAD (no branch)')).toBe('HEAD')

    // The header is a record of its own, ahead of the entries.
    const state = await gitChanges(repoHost('## No commits yet on main\0?? new.ts\0').host, '/repo')
    expect(state).toMatchObject({
      kind: 'ready',
      changes: [{ path: 'new.ts', status: 'untracked' }],
      status: { branch: 'main', prefix: '' },
    })
    await expect(gitChanges(repoHost('## main').host, '/repo')).resolves.toEqual({
      kind: 'error',
      message: 'git status returned an incomplete porcelain record',
    })
  })

  it('derives the uncommitted comparison from a status already read', async () => {
    const status = ['## main', 'MM sub/both.ts', '?? sub/new.ts'].join('\0') + '\0'
    const read = await gitChanges(repoHost(status, 'sub/\n').host, '/repo/sub')
    // Only HEAD's check and its diff run: no second probe or status.
    const { host, call } = mockedHost(
      reply({ stdout: `${'a'.repeat(40)}\n` }),
      reply({ stdout: 'M\0sub/both.ts\0' }),
    )
    await expect(gitUncommittedFrom(host, '/repo/sub', read)).resolves.toMatchObject({
      kind: 'ready',
      scope: 'uncommitted',
      changes: [
        { path: 'both.ts', status: 'modified', x: 'M', y: 'M' },
        { path: 'new.ts', status: 'untracked' },
      ],
    })
    expect(call.mock.calls.map((call) => (call as unknown[])[1])).toMatchObject([
      { args: ['--no-optional-locks', 'rev-parse', '--verify', '--quiet', 'HEAD'] },
      { args: expect.arrayContaining(['--no-optional-locks', 'diff', 'HEAD']) },
    ])
    // A status that could not be read is the comparison's answer as is.
    const failed = { kind: 'error', message: 'git status timed out' } as const
    await expect(gitUncommittedFrom(host, '/repo/sub', failed)).resolves.toBe(failed)
  })

  it('returns explicit errors for truncated and malformed status output', async () => {
    const truncated = mockedHost(reply({ stdout: 'true\n' }), reply({ stdout: ' M partial', stdout_truncated: true }))
    await expect(gitComparison(truncated.host, '/repo', 'unstaged')).resolves.toEqual({
      kind: 'error',
      message: 'git status stdout was truncated',
    })

    const malformed = repoHost('R  new.ts\0')
    await expect(gitComparison(malformed.host, '/repo', 'staged')).resolves.toEqual({
      kind: 'error',
      message: 'git status returned an incomplete rename record',
    })
  })

  it('distinguishes a non-repository from an exec failure', async () => {
    const outside = mockedHost(reply({ exit_code: 128, stderr: 'not a git repository' }))
    await expect(gitComparison(outside.host, '/tmp', 'uncommitted')).resolves.toEqual({
      kind: 'not-a-repo',
    })

    const rejectedRepo = mockedHost(reply({ exit_code: 128, stderr: 'fatal: detected dubious ownership' }))
    await expect(gitComparison(rejectedRepo.host, '/repo', 'uncommitted')).resolves.toEqual({
      kind: 'error',
      message: 'fatal: detected dubious ownership',
    })

    const failed = mockedHost(new Error('shell worker disconnected'))
    await expect(gitComparison(failed.host, '/repo', 'uncommitted')).resolves.toEqual({
      kind: 'error',
      message: 'git execution failed: shell worker disconnected',
    })
  })
})

describe('gitReadSource', () => {
  it('resolves empty, HEAD, index, revision, and worktree descriptors', async () => {
    const empty = mockedHost()
    await expect(gitReadSource(empty.host, '/repo', { kind: 'empty' })).resolves.toBe('')
    expect(empty.call).not.toHaveBeenCalled()

    const head = mockedHost(reply({ stdout: 'committed\n' }))
    await expect(
      gitReadSource(head.host, '/repo', { kind: 'head', path: 'src/app.ts' }),
    ).resolves.toBe('committed\n')
    expect(head.call).toHaveBeenCalledWith('shell::exec', {
      command: 'git',
      args: ['--no-optional-locks', 'show', 'HEAD:./src/app.ts'],
      cwd: '/repo',
      timeout_ms: 15_000,
      env: IN_ENGLISH,
    })

    const index = mockedHost(reply({ stdout: 'staged\n' }))
    await expect(
      gitReadSource(index.host, '/repo', { kind: 'index', path: 'src/app.ts' }),
    ).resolves.toBe('staged\n')
    expect(index.call).toHaveBeenCalledWith('shell::exec', {
      command: 'git',
      args: ['--no-optional-locks', 'show', ':./src/app.ts'],
      cwd: '/repo',
      timeout_ms: 15_000,
      env: IN_ENGLISH,
    })

    const revision = mockedHost(reply({ stdout: 'historical\n' }))
    await expect(
      gitReadSource(revision.host, '/repo', {
        kind: 'revision',
        revision: 'abc123',
        path: 'src/app.ts',
      }),
    ).resolves.toBe('historical\n')
    expect(revision.call).toHaveBeenCalledWith('shell::exec', {
      command: 'git',
      args: ['--no-optional-locks', 'show', 'abc123:./src/app.ts'],
      cwd: '/repo',
      timeout_ms: 15_000,
      env: IN_ENGLISH,
    })

    const worktree = mockedHost({ content: 'working\n', is_utf8: true, more_lines: false })
    await expect(
      gitReadSource(worktree.host, '/repo', { kind: 'worktree', path: 'src/app.ts' }),
    ).resolves.toBe('working\n')
    expect(worktree.call).toHaveBeenCalledWith('coder::read-file', {
      path: '/repo/src/app.ts',
    })
  })

  it('rejects binary, partial, failed, and truncated reads', async () => {
    const binary = mockedHost({ content: null, is_utf8: false, more_lines: false })
    await expect(
      gitReadSource(binary.host, '/repo', { kind: 'worktree', path: 'image.png' }),
    ).rejects.toThrow('binary file: image.png')

    const partial = mockedHost({ content: 'prefix', is_utf8: true, more_lines: true })
    await expect(
      gitReadSource(partial.host, '/repo', { kind: 'worktree', path: 'large.txt' }),
    ).rejects.toThrow('worktree read was truncated: large.txt')

    const missing = mockedHost(reply({ exit_code: 128, stderr: 'fatal: path does not exist' }))
    await expect(
      gitReadSource(missing.host, '/repo', { kind: 'head', path: 'missing.ts' }),
    ).rejects.toThrow('fatal: path does not exist')

    const truncated = mockedHost(reply({ stdout: 'prefix', stdout_truncated: true }))
    await expect(
      gitReadSource(truncated.host, '/repo', { kind: 'index', path: 'large.ts' }),
    ).rejects.toThrow('git show index stdout was truncated')

    const gitBinary = mockedHost(reply({ stdout: 'header\0binary' }))
    await expect(
      gitReadSource(gitBinary.host, '/repo', {
        kind: 'revision',
        revision: 'abc123',
        path: 'image.png',
      }),
    ).rejects.toThrow('binary file: image.png')

    const invalidUtf8 = mockedHost(reply({ stdout: 'invalid\uFFFDbytes' }))
    await expect(
      gitReadSource(invalidUtf8.host, '/repo', { kind: 'head', path: 'archive.bin' }),
    ).rejects.toThrow('binary file: archive.bin')
  })
})

describe('git metadata', () => {
  it('returns recent commit ids and subjects and bounds the requested count', async () => {
    const first = 'a'.repeat(40)
    const second = 'b'.repeat(40)
    const { host, call } = mockedHost(
      reply({ stdout: 'true\n' }),
      reply({ stdout: `${first}\n` }),
      reply({ stdout: `${first}\0First subject\n${second}\0Second subject\n` }),
    )

    await expect(gitRecentCommits(host, '/repo', 1_000)).resolves.toEqual({
      kind: 'ready',
      commits: [
        { sha: first, subject: 'First subject' },
        { sha: second, subject: 'Second subject' },
      ],
    })
    expect(call).toHaveBeenNthCalledWith(3, 'shell::exec', {
      command: 'git',
      args: ['--no-optional-locks', 'log', '--max-count=100', '--format=%H%x00%s'],
      cwd: '/repo',
      timeout_ms: 15_000,
      env: IN_ENGLISH,
    })
  })

  it('returns no commits for an unborn repository', async () => {
    // The log runs beside HEAD's check, and fails on an unborn HEAD.
    const { host, call } = mockedHost(
      reply({ stdout: 'true\n' }),
      reply({ exit_code: 1 }),
      reply({ exit_code: 128, stderr: 'fatal: your current branch does not have any commits yet' }),
    )
    await expect(gitRecentCommits(host, '/repo')).resolves.toEqual({
      kind: 'ready',
      commits: [],
    })
    expect(call).toHaveBeenCalledTimes(3)
  })

  it('lists local and remote refs while omitting symbolic remote HEAD aliases', async () => {
    const localSha = 'c'.repeat(40)
    const remoteSha = 'd'.repeat(40)
    const output =
      [
        `refs/heads/main\0${localSha}\0*\0`,
        `refs/remotes/origin/HEAD\0${remoteSha}\0 \0refs/remotes/origin/main`,
        `refs/remotes/origin/main\0${remoteSha}\0 \0`,
      ].join('\n') + '\n'
    const { host, call } = mockedHost(
      reply({ stdout: 'true\n' }),
      reply({ stdout: output }),
    )

    await expect(gitRefs(host, '/repo')).resolves.toEqual({
      kind: 'ready',
      refs: [
        {
          kind: 'local',
          name: 'main',
          fullName: 'refs/heads/main',
          sha: localSha,
          current: true,
        },
        {
          kind: 'remote',
          name: 'origin/main',
          fullName: 'refs/remotes/origin/main',
          sha: remoteSha,
          current: false,
        },
      ],
    })
    expect(call).toHaveBeenNthCalledWith(2, 'shell::exec', {
      command: 'git',
      args: ['--no-optional-locks', 
        'for-each-ref',
        '--sort=refname',
        '--format=%(refname)%00%(objectname)%00%(HEAD)%00%(symref)',
        'refs/heads/',
        'refs/remotes/',
      ],
      cwd: '/repo',
      timeout_ms: 15_000,
      env: IN_ENGLISH,
    })
  })

  it('fails closed on malformed metadata', async () => {
    const commits = mockedHost(
      reply({ stdout: 'true\n' }),
      reply({ stdout: `${'a'.repeat(40)}\n` }),
      reply({ stdout: 'not-a-hash\0subject\n' }),
    )
    await expect(gitRecentCommits(commits.host, '/repo')).resolves.toEqual({
      kind: 'error',
      message: 'git log returned an invalid commit id',
    })

    const refs = mockedHost(
      reply({ stdout: 'true\n' }),
      reply({ stdout: `refs/tags/v1\0${'a'.repeat(40)}\0 \0\n` }),
    )
    await expect(gitRefs(refs.host, '/repo')).resolves.toEqual({
      kind: 'error',
      message: 'git for-each-ref returned an unexpected ref',
    })
  })
})

describe('gitHeadBaseline', () => {
  it("reads the committed body from the file's own directory", async () => {
    const { host, call } = mockedHost(reply({ stdout: 'committed\n' }))

    await expect(
      gitHeadBaseline(host, '/root/nested/src', 'app.ts'),
    ).resolves.toBe('committed\n')
    expect(call).toHaveBeenCalledWith('shell::exec', {
      command: 'git',
      args: ['--no-optional-locks', 'show', 'HEAD:./app.ts'],
      cwd: '/root/nested/src',
      timeout_ms: 15_000,
      env: IN_ENGLISH,
    })
  })

  it('reports absence instead of an empty body', async () => {
    const untracked = mockedHost(
      reply({ exit_code: 128, stderr: "fatal: path 'app.ts' does not exist" }),
    )
    await expect(
      gitHeadBaseline(untracked.host, '/root', 'app.ts'),
    ).resolves.toBeNull()

    const truncated = mockedHost(
      reply({ stdout: 'partial', stdout_truncated: true }),
    )
    await expect(
      gitHeadBaseline(truncated.host, '/root', 'app.ts'),
    ).resolves.toBeNull()

    const binary = mockedHost(reply({ stdout: 'PNG\0data' }))
    await expect(
      gitHeadBaseline(binary.host, '/root', 'logo.png'),
    ).resolves.toBeNull()

    const failed = mockedHost(new Error('exec unavailable'))
    await expect(
      gitHeadBaseline(failed.host, '/root', 'app.ts'),
    ).resolves.toBeNull()
  })
})
