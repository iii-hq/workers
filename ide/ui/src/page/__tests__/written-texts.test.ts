import type { Host } from '@iii-dev/console-ui'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { gitChanges } from '../git'
import { gitDescribeChanges } from '../git-log'
import {
  writeBranchForChanges,
  writeBranchForCommit,
  writeBranchForItsCommits,
  writeBranchForStash,
  writeStashMessage,
} from '../written-texts'

vi.mock('../writing-scope', () => ({ writingScope: async () => ['repo:ada/app'] }))
vi.mock('../git', () => ({
  gitChanges: vi.fn(),
  IN_ENGLISH: { LANGUAGE: 'C' },
  READ_ONLY: '--no-optional-locks',
}))
vi.mock('../git-log', () => ({
  gitDescribeChanges: vi.fn(async () => 'DIFF'),
  gitStashFiles: async () => [{ path: 'login.ts', status: 'modified' }],
}))

let calls: { id: string; payload: Record<string, unknown> }[]
let git: Record<string, string>
let ran: string[][]
/** What `rev-parse` says: the top of the checkout and the folder below it. */
let place: string
const HIDDEN = '\n\nChanged too, but not shown here:\n'

const host = {
  iii: {
    call: async (id: string, payload: Record<string, unknown>) => {
      if (id === 'coder::info') return { base_paths: ['/repo'], non_accessible_globs: ['**/.env'] }
      if (id === 'shell::exec') {
        const args = payload.args as string[]
        ran.push(args)
        const [flag, command] = args
        if (command === 'rev-parse') return { exit_code: 0, stdout: place, stderr: '' }
        expect(flag).toBe('--no-optional-locks')
        const stdout = git[command]
        return { exit_code: stdout === undefined ? 1 : 0, stdout: stdout ?? '', stderr: '' }
      }
      calls.push({ id, payload })
      return { text: 'written', model: 'small::one' }
    },
  },
} as unknown as Host

const change = (path: string, status = 'modified') => ({ path, status, staged: false })
const described = () => vi.mocked(gitDescribeChanges).mock.calls.map(([, , entries]) => entries.map(({ path }) => path))

beforeEach(() => {
  calls = []
  ran = []
  place = '/repo\n\n'
  git = { 'for-each-ref': 'fix/logout\nmain\n', log: 'Login form\nIts errors\n' }
  vi.mocked(gitDescribeChanges).mockClear()
  vi.mocked(gitChanges).mockResolvedValue({
    kind: 'ready',
    changes: [change('a.ts'), change('web/.env'), change('new.ts', 'untracked')],
  } as never)
})

describe('a stash message', () => {
  it('is written from the chosen files, and names the protected ones only', async () => {
    const files = [change('a.ts'), change('.env')] as never
    expect(await writeStashMessage(host, '/repo', files)).toEqual({ text: 'written', model: 'small::one' })
    expect(described()).toEqual([['a.ts']])
    expect(calls).toEqual([
      { id: 'shell::scm::stash-message', payload: { text: `The changes set aside:\nDIFF${HIDDEN}- .env`, scope: ['repo:ada/app'] } },
    ])
  })

  it('takes new files only when the stash does', async () => {
    await writeStashMessage(host, '/repo', { untracked: false })
    await writeStashMessage(host, '/repo', { untracked: true })
    expect(described()).toEqual([['a.ts'], ['a.ts', 'new.ts']])
  })

  it('is about the whole checkout when only a folder of it is open', async () => {
    place = '/repo\nweb/\n'
    await writeStashMessage(host, '/repo/web', { untracked: false })
    expect(vi.mocked(gitChanges).mock.lastCall?.[1]).toBe('/repo')
    expect(vi.mocked(gitDescribeChanges).mock.lastCall?.[1]).toBe('/repo')
  })

  it('asks nobody when it cannot tell where the folder is', async () => {
    place = ''
    await expect(writeStashMessage(host, '/repo', [change('a.ts')] as never)).rejects.toThrow("can't be read")
    expect(calls).toEqual([])
  })

  it('asks nobody when nothing has changed after all', async () => {
    vi.mocked(gitDescribeChanges).mockResolvedValueOnce('')
    await expect(writeStashMessage(host, '/repo', [change('a.ts')] as never)).rejects.toThrow('no changes')
    await expect(writeStashMessage(host, '/repo', [])).rejects.toThrow('no changes')
    expect(calls).toEqual([])
  })
})

describe('a branch name', () => {
  const text = () => calls[0].payload.text

  it('has no content of a file that was or becomes a protected one', async () => {
    const files = [{ ...change('env.ts', 'renamed'), renameFrom: 'web/.env' }, change('.env', 'deleted'), change('a.ts')]
    await writeStashMessage(host, '/repo', files as never)
    expect(described()).toEqual([['a.ts']])
  })

  it('knows the names chosen last, and is changed on request', async () => {
    await writeBranchForCommit(host, '/repo', 'Add a login form', { previous: 'login', change: 'again' })
    expect(calls[0]).toEqual({
      id: 'shell::scm::branch-name',
      payload: {
        text: 'Recent branch names in this repository:\n- fix/logout\n- main\n\nWhat the branch is for:\nAdd a login form',
        scope: ['repo:ada/app'],
        previous: 'login',
        change: 'again',
      },
    })
  })

  it('comes from the uncommitted changes, a stash or the commits of a branch', async () => {
    git = { log: git.log }
    await writeBranchForChanges(host, '/repo')
    expect(text()).toBe(`What the branch is for:\nDIFF${HIDDEN}- web/.env`)
    calls = []
    await writeBranchForStash(host, '/repo', { sha: 'abc', message: 'login' })
    expect(text()).toBe('What the branch is for:\nlogin\nIts files:\n- login.ts')
    calls = []
    await writeBranchForItsCommits(host, '/repo', 'old', 'trunk')
    expect(text()).toBe('What the branch is for:\nLogin form\nIts errors')
  })

  it('leaves out the commits of the usual branches, but not of the one it renames', async () => {
    const left = async (branch: string, defaultBranch: string | null) => {
      ran = []
      await writeBranchForItsCommits(host, '/repo', branch, defaultBranch)
      const args = ran.find(([, command]) => command === 'log')!
      return args.slice(args.indexOf('--not') + 1, -1)
    }
    const main = ['--glob=refs/[h]eads/main', '--glob=refs/remotes/*/main']
    const master = ['--glob=refs/[h]eads/master', '--glob=refs/remotes/*/master']
    const trunk = ['--glob=refs/[h]eads/trunk', '--glob=refs/remotes/*/trunk']
    expect(await left('old', 'trunk')).toEqual(['--glob=refs/remotes/*/HEAD', ...trunk, ...main, ...master])
    expect(await left('main', 'trunk')).toEqual(['--glob=refs/remotes/*/HEAD', ...trunk, ...master])
    expect(await left('main', null)).toEqual(['--glob=refs/remotes/*/HEAD', ...main, ...master])
  })

  it('asks nobody for a branch without commits of its own', async () => {
    git = { log: '\n' }
    await expect(writeBranchForItsCommits(host, '/repo', 'old', null)).rejects.toThrow('no commits of its own')
    expect(calls).toEqual([])
  })
})
