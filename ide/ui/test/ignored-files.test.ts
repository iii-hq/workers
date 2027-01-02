/* A file git ignores, such as `.env`, is in no commit: where new commits bring
   one of its name, git replaces it and keeps no copy. Against a real git.
   Outside `src` because it drives git through node APIs (see git-host.ts). */

import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  CheckoutBlocked,
  checkoutAndRebase,
  checkoutBranch,
  checkoutRemoteBranch,
  mergeIntoCurrent,
  newBranchHere,
  pullInto,
  rebaseCurrent,
} from '../src/page/branch-actions'
import { refuseRevertOverIgnored } from '../src/page/ignored-files'
import { listWorktrees, mergeBranch, mergeWorktree, updateBranch } from '../src/page/worktrees'
import { commit, env, host, sh } from './git-host'

let dir: string
let repo: string

const at = (...path: string[]) => join(repo, ...path)
const read = (...path: string[]) => readFileSync(at(...path), 'utf8')
/** Commits `content` as `file`, which git ignores. */
const force = (cwd: string, file: string, content: string) => {
  writeFileSync(join(cwd, file), content)
  sh(cwd, 'add', '-f', file)
  sh(cwd, 'commit', '-q', '-m', `brings ${file}`)
}

/** `main`, and `side` one commit ahead of it that brings `.env`, also as
    `origin/side`. `.env` is the person's own on `main`. */
beforeEach(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), 'ide-ignored-')))
  env.HOME = dir
  env.XDG_CONFIG_HOME = dir
  repo = join(dir, 'repo')
  sh(dir, 'init', '-q', '-b', 'main', repo)
  writeFileSync(at('.gitignore'), '.env\nlogs\n')
  sh(repo, 'add', '.')
  sh(repo, 'commit', '-q', '-m', 'base')
  sh(repo, 'switch', '-q', '-c', 'side')
  force(repo, '.env', 'theirs')
  sh(repo, 'switch', '-q', 'main')
  sh(dir, 'clone', '-q', '--bare', repo, join(dir, 'origin.git'))
  sh(repo, 'remote', 'add', 'origin', join(dir, 'origin.git'))
  sh(repo, 'fetch', '-q', 'origin')
  writeFileSync(at('.env'), 'mine')
})

afterEach(() => rmSync(dir, { recursive: true, force: true }))

/** `main` gets a commit of its own, so that nothing is a fast-forward. */
const diverge = () => commit(repo, 'b.txt', 'b', 'mine')

/** What `run` says when it is refused. A checkout lists the files, for its
    dialog. */
const refusal = (run: () => Promise<unknown>) =>
  run().then(
    () => 'it went ahead',
    (error: unknown) => (error instanceof CheckoutBlocked ? error.files.join() : String(error)),
  )

/** `run` is refused and says why; `.env` and the branch are as before. */
async function keeps(run: () => Promise<unknown>) {
  const head = sh(repo, 'rev-parse', 'HEAD')
  const why = await refusal(run)
  expect(read('.env')).toBe('mine')
  expect(why).toContain('.env')
  expect([sh(repo, 'rev-parse', 'HEAD'), sh(repo, 'status', '--porcelain')]).toEqual([head, ''])
  expect(sh(repo, 'symbolic-ref', '--short', 'HEAD')).toBe('main')
}

describe('a file git ignores stays when the new commits bring one of its name', () => {
  it('in a fast-forward', async () => {
    sh(repo, 'branch', '-q', '--set-upstream-to=origin/side', 'main')
    await keeps(async () => updateBranch(host, await listWorktrees(host, repo), 'main'))
    await keeps(async () => mergeBranch(host, await listWorktrees(host, repo), 'side', { squash: false, message: '' }))
  })

  it('in a merge', async () => {
    await keeps(() => mergeIntoCurrent(host, repo, 'main', 'side'))
    diverge()
    await keeps(() => mergeIntoCurrent(host, repo, 'main', 'side'))
  })

  it('in a rebase', async () => {
    diverge()
    await keeps(() => rebaseCurrent(host, repo, 'main', 'side'))
    sh(repo, 'branch', 'other', 'main~1')
    await keeps(() => checkoutAndRebase(host, repo, 'other', 'side'))
    await keeps(() => checkoutAndRebase(host, repo, 'side', 'main'))
  })

  it.each([false, true])('in a pull (rebase: %s)', async (rebase) => {
    diverge()
    // Nobody fetched these yet.
    sh(repo, 'update-ref', '-d', 'refs/remotes/origin/side')
    await keeps(() => pullInto(host, repo, 'main', 'origin/side', rebase))
  })

  it('in a checkout', async () => {
    await keeps(() => checkoutBranch(host, repo, 'side'))
    await keeps(() => checkoutBranch(host, repo, 'side', 'smart'))
    await keeps(() => newBranchHere(host, repo, 'next', 'side'))
    sh(repo, 'branch', '-q', '-D', 'side')
    await keeps(() => checkoutRemoteBranch(host, repo, 'origin/side', ['main']))
  })

  it('in a worktree that is merged away', async () => {
    const other = join(dir, 'repo.feature')
    sh(repo, 'worktree', 'add', '-q', '-b', 'feature', other)
    commit(other, 'c.txt', 'c', 'two')
    writeFileSync(join(other, '.env'), 'mine')
    rmSync(at('.env'))
    sh(repo, 'merge', '-q', '--ff-only', 'side')
    const tip = sh(other, 'rev-parse', 'HEAD')
    const list = await listWorktrees(host, repo)
    const feature = list.worktrees.find((wt) => wt.branch === 'feature')
    if (!feature) throw new Error('no such worktree')
    for (const squash of [false, true]) {
      const why = await refusal(() => mergeWorktree(host, list, feature, { squash, message: 'two' }))
      expect(readFileSync(join(other, '.env'), 'utf8')).toBe('mine')
      expect(why).toContain('.env')
      // With squash its commits are one by then, as after a conflict.
      if (!squash) expect(sh(other, 'rev-parse', 'HEAD')).toBe(tip)
    }
  })

  it('also below a folder, and from a page that is open in one', async () => {
    mkdirSync(at('app', 'logs'), { recursive: true })
    sh(repo, 'switch', '-q', 'side', '--force')
    sh(repo, 'rm', '-q', '.env')
    force(repo, 'app/logs/[id].txt', 'theirs')
    sh(repo, 'switch', '-q', 'main')
    mkdirSync(at('app', 'logs'), { recursive: true })
    writeFileSync(at('app', 'logs', '[id].txt'), 'mine')
    diverge()
    const why = await refusal(() => mergeIntoCurrent(host, at('app'), 'main', 'side'))
    expect(read('app', 'logs', '[id].txt')).toBe('mine')
    expect(why).toContain('app/logs/[id].txt')
  })
})

describe('it stays where only the way there replaces it', () => {
  /** `topic` once had `.env` and stopped tracking it; the person has one. */
  const once = () => {
    rmSync(at('.env'))
    sh(repo, 'switch', '-q', '-c', 'topic')
    force(repo, '.env', 'theirs')
    sh(repo, 'rm', '-q', '.env')
    sh(repo, 'commit', '-q', '-m', 'stops tracking it')
    sh(repo, 'switch', '-q', 'main')
    diverge()
    sh(repo, 'switch', '-q', 'topic')
    writeFileSync(at('.env'), 'mine')
  }

  it('in a commit that the rebase makes anew', async () => {
    once()
    await expect(rebaseCurrent(host, repo, 'topic', 'main')).rejects.toThrow('.env')
    expect(read('.env')).toBe('mine')
  })

  it.each([
    ['rebase.updateRefs', 'true'],
    ['rebase.rebaseMerges', 'true'],
    ['rebase.backend', 'apply'],
  ])('in a rebase that %s makes begin earlier', async (setting, value) => {
    rmSync(at('.env'))
    sh(repo, 'switch', '-q', '-c', 'topic')
    force(repo, '.env', 'theirs')
    sh(repo, 'branch', 'stacked')
    sh(repo, 'rm', '-q', '.env')
    sh(repo, 'commit', '-q', '-m', 'stops tracking it')
    sh(repo, 'switch', '-q', '-c', 'line')
    commit(repo, 'd.txt', 'd', 'on')
    sh(repo, 'switch', '-q', 'topic')
    sh(repo, 'merge', '-q', '--no-ff', '--no-edit', 'line')
    sh(repo, 'config', setting, value)
    writeFileSync(at('.env'), 'mine')
    const why = await refusal(() => rebaseCurrent(host, repo, 'topic', 'main'))
    expect(read('.env')).toBe('mine')
    expect(why).toContain('.env')
  })

  it('in a rebase that makes a merge anew which brought it', async () => {
    rmSync(at('.env'))
    sh(repo, 'switch', '-q', '-c', 'line')
    commit(repo, 'd.txt', 'd', 'on')
    sh(repo, 'switch', '-q', '-c', 'topic', 'main')
    commit(repo, 'c.txt', 'c', 'two')
    sh(repo, 'merge', '-q', '--no-ff', '--no-commit', 'line')
    force(repo, '.env', 'theirs')
    sh(repo, 'rm', '-q', '.env')
    sh(repo, 'commit', '-q', '-m', 'stops tracking it')
    writeFileSync(at('.env'), 'mine')
    sh(repo, 'config', 'rebase.rebaseMerges', 'true')
    const why = await refusal(() => rebaseCurrent(host, repo, 'topic', 'main'))
    expect(read('.env')).toBe('mine')
    expect(why).toContain('.env')
  })

  it('in a pull after the remote branch went back', async () => {
    rmSync(at('.env'))
    sh(repo, 'switch', '-q', 'side')
    sh(repo, 'rm', '-q', '.env')
    sh(repo, 'commit', '-q', '-m', 'stops tracking it')
    sh(repo, 'push', '-q', 'origin', 'side')
    commit(repo, 'c.txt', 'c', 'mine')
    sh(repo, 'push', '-q', '--force', join(dir, 'origin.git'), 'side~2:side')
    writeFileSync(at('.env'), 'mine')
    await expect(pullInto(host, repo, 'side', 'origin/side', true)).rejects.toThrow('.env')
    expect(read('.env')).toBe('mine')
  })

  it('in a folder that was renamed here', async () => {
    rmSync(at('.env'))
    mkdirSync(at('a'))
    for (const name of ['one', 'two']) writeFileSync(at('a', name), `${name}\n`)
    sh(repo, 'add', '.')
    sh(repo, 'commit', '-q', '-m', 'a folder')
    sh(repo, 'switch', '-q', '-c', 'brings')
    force(repo, 'a/.env', 'theirs')
    sh(repo, 'switch', '-q', 'main')
    sh(repo, 'mv', 'a', 'b')
    sh(repo, 'commit', '-q', '-m', 'renames it')
    writeFileSync(at('b', '.env'), 'mine')
    await expect(mergeIntoCurrent(host, repo, 'main', 'brings')).rejects.toThrow('b/.env')
    expect(read('b', '.env')).toBe('mine')
  })

  it('a file where a folder comes, and a folder where a file does', async () => {
    sh(repo, 'switch', '-q', '--force', 'side')
    sh(repo, 'rm', '-q', '.env')
    mkdirSync(at('logs'))
    force(repo, 'logs/new', 'theirs')
    sh(repo, 'branch', 'folder')
    sh(repo, 'rm', '-q', '-r', 'logs')
    force(repo, 'logs', 'theirs')
    sh(repo, 'switch', '-q', 'main')
    diverge()
    writeFileSync(at('logs'), 'mine')
    await expect(mergeIntoCurrent(host, repo, 'main', 'folder')).rejects.toThrow('logs')
    await expect(rebaseCurrent(host, repo, 'main', 'folder')).rejects.toThrow('logs')
    expect(read('logs')).toBe('mine')
    rmSync(at('logs'))
    mkdirSync(at('logs'))
    writeFileSync(at('logs', 'mine'), 'mine')
    await expect(mergeIntoCurrent(host, repo, 'main', 'side')).rejects.toThrow('logs/mine')
    await expect(checkoutBranch(host, repo, 'side')).rejects.toMatchObject({ files: ['logs'] })
    expect(read('logs', 'mine')).toBe('mine')
  })

  it('under a name of another case, where the disk makes no difference', async () => {
    sh(repo, 'switch', '-q', '--force', 'side')
    sh(repo, 'rm', '-q', '.env')
    writeFileSync(at('CLAUDE.md'), 'theirs')
    mkdirSync(at('LOGS'))
    writeFileSync(at('LOGS', 'new'), 'theirs')
    sh(repo, 'add', '-f', 'CLAUDE.md', 'LOGS')
    sh(repo, 'commit', '-q', '-m', 'brings them')
    sh(repo, 'switch', '-q', 'main')
    sh(repo, 'config', 'core.ignorecase', 'true')
    for (const name of ['claude.md', 'logs']) {
      writeFileSync(at(name), 'mine')
      await expect(mergeIntoCurrent(host, repo, 'main', 'side')).rejects.toThrow(name)
      rmSync(at(name))
    }
  })

  describe('with a git that can’t merge without touching a file', () => {
    /** As one before 2.38 answers. */
    const old = {
      iii: {
        call: async (fn: string, payload: { args?: string[] }) =>
          payload.args?.includes('merge-tree')
            ? { exit_code: 129, stdout: '', stderr: 'usage: git merge-tree', timed_out: false, stdout_truncated: false }
            : host.iii.call(fn, payload),
      },
    } as unknown as typeof host

    it('in a merge and a revert', async () => {
      await keeps(() => mergeIntoCurrent(old, repo, 'main', 'side'))
      diverge()
      await keeps(() => mergeIntoCurrent(old, repo, 'main', 'side'))
      await keeps(() => refuseRevertOverIgnored(old, repo, 'main', 'side'))
    })

    it('and when the two parted more than once, it refuses', async () => {
      diverge()
      sh(repo, 'branch', 'mine')
      sh(repo, 'switch', '-q', '-c', 'other', 'main~1')
      commit(repo, 'c.txt', 'c', 'two')
      sh(repo, 'merge', '-q', '--no-edit', 'mine')
      sh(repo, 'switch', '-q', 'main')
      sh(repo, 'merge', '-q', '--no-edit', 'other~1')
      await expect(mergeIntoCurrent(old, repo, 'main', 'other')).rejects.toThrow('parted more than once')
    })

    it('and where a folder may have been renamed, it refuses; else it goes on', async () => {
      mkdirSync(at('a'))
      commit(repo, 'a/one', 'one', 'a folder')
      sh(repo, 'branch', 'plain')
      sh(repo, 'switch', '-q', '-c', 'adds')
      commit(repo, 'a/two', 'two', 'adds to it')
      sh(repo, 'switch', '-q', 'main')
      sh(repo, 'mv', 'a', 'b')
      sh(repo, 'commit', '-q', '-m', 'renames it')
      await expect(mergeIntoCurrent(old, repo, 'main', 'adds')).rejects.toThrow('a is gone on one side')
      sh(repo, 'switch', '-q', 'adds')
      await expect(mergeIntoCurrent(old, repo, 'adds', 'main')).rejects.toThrow('a is gone on one side')
      sh(repo, 'switch', '-q', 'plain')
      commit(repo, 'c.txt', 'c', 'two')
      await mergeIntoCurrent(old, repo, 'plain', 'adds')
      expect([read('a', 'two'), read('.env')]).toEqual(['two', 'mine'])
    })
  })

  it('a folder whose first name alone is more than an answer holds', async () => {
    sh(repo, 'switch', '-q', '--force', 'side')
    sh(repo, 'rm', '-q', '.env')
    force(repo, 'logs', 'theirs')
    sh(repo, 'switch', '-q', 'main')
    mkdirSync(at('logs'))
    writeFileSync(at('logs', 'mine'), 'mine')
    const short = {
      iii: {
        call: async (fn: string, payload: { args?: string[] }) => {
          const out = (await host.iii.call(fn, payload)) as { stdout: string }
          return payload.args?.includes('--others')
            ? { ...out, stdout: out.stdout.slice(0, 3), stdout_truncated: true }
            : out
        },
      },
    } as unknown as typeof host
    await expect(mergeIntoCurrent(short, repo, 'main', 'side')).rejects.toThrow('log')
    expect(read('logs', 'mine')).toBe('mine')
  })

  it('in a revert', async () => {
    rmSync(at('.env'))
    sh(repo, 'switch', '-q', 'side')
    sh(repo, 'rm', '-q', '.env')
    sh(repo, 'commit', '-q', '-m', 'stops tracking it')
    writeFileSync(at('.env'), 'mine')
    await expect(refuseRevertOverIgnored(host, repo, 'HEAD', 'HEAD~1')).rejects.toThrow('.env')
  })

  it('in a revert after its folder was renamed', async () => {
    mkdirSync(at('a'))
    for (const name of ['one', 'two']) writeFileSync(at('a', name), `${name}\n`)
    sh(repo, 'add', '.')
    force(repo, 'a/.env', 'theirs')
    sh(repo, 'rm', '-q', 'a/.env')
    sh(repo, 'commit', '-q', '-m', 'stops tracking it')
    const stopped = sh(repo, 'rev-parse', 'HEAD')
    sh(repo, 'mv', 'a', 'b')
    sh(repo, 'commit', '-q', '-m', 'renames it')
    writeFileSync(at('b', '.env'), 'mine')
    await expect(refuseRevertOverIgnored(host, repo, stopped, `${stopped}~1`)).rejects.toThrow('b/.env')
  })

  it('in a merge into a branch without a commit', async () => {
    writeFileSync(at('.git', 'info', 'exclude'), '.env\n')
    sh(repo, 'switch', '-q', '--orphan', 'empty')
    await expect(mergeIntoCurrent(host, repo, 'empty', 'side')).rejects.toThrow('.env')
    expect(read('.env')).toBe('mine')
  })

  it('in a repository of its own that lies in an ignored folder', async () => {
    sh(repo, 'switch', '-q', '--force', 'side')
    sh(repo, 'rm', '-q', '.env')
    mkdirSync(at('logs', 'lib'), { recursive: true })
    force(repo, 'logs/lib/x', 'theirs')
    sh(repo, 'switch', '-q', 'main')
    diverge()
    mkdirSync(at('logs'), { recursive: true })
    sh(dir, 'init', '-q', at('logs', 'lib'))
    writeFileSync(at('logs', 'lib', 'x'), 'mine')
    await expect(mergeIntoCurrent(host, repo, 'main', 'side')).rejects.toThrow('logs/lib')
    await expect(rebaseCurrent(host, repo, 'main', 'side')).rejects.toThrow('logs/lib')
    expect(read('logs', 'lib', 'x')).toBe('mine')
  })
})

describe('it is in nobody’s way otherwise', () => {
  it('when the commits don’t touch it', async () => {
    sh(repo, 'branch', 'plain')
    diverge()
    sh(repo, 'switch', '-q', 'plain')
    commit(repo, 'c.txt', 'c', 'two')
    sh(repo, 'switch', '-q', 'main')
    await mergeIntoCurrent(host, repo, 'main', 'plain')
    await rebaseCurrent(host, repo, 'main', 'plain')
    expect([read('.env'), read('c.txt')]).toEqual(['mine', 'c'])
  })

  it('when this branch stopped tracking it, and the other one only still has it', async () => {
    rmSync(at('.env'))
    sh(repo, 'switch', '-q', 'side')
    sh(repo, 'switch', '-q', '-c', 'untracked')
    sh(repo, 'rm', '-q', '--cached', '.env')
    sh(repo, 'commit', '-q', '-m', 'stops tracking it')
    writeFileSync(at('.env'), 'mine')
    sh(repo, 'branch', 'later', 'side')
    // Another worktree, so that `side` moves on without a checkout here.
    const other = join(dir, 'later')
    sh(repo, 'worktree', 'add', '-q', other, 'later')
    commit(other, 'd.txt', 'd', 'on')
    await mergeIntoCurrent(host, repo, 'untracked', 'later')
    expect([read('.env'), read('d.txt')]).toEqual(['mine', 'd'])
    // Nothing to replay: git leaves the files alone, and so the rebase goes on.
    await rebaseCurrent(host, repo, 'untracked', 'side')
    expect(read('.env')).toBe('mine')
  })

  it('when the branch to rebase has it, and git goes straight to the other one', async () => {
    rmSync(at('.env'))
    sh(repo, 'switch', '-q', 'side')
    sh(repo, 'branch', 'older')
    sh(repo, 'rm', '-q', '--cached', '.env')
    sh(repo, 'commit', '-q', '-m', 'stops tracking it')
    const other = join(dir, 'older')
    sh(repo, 'worktree', 'add', '-q', other, 'older')
    commit(other, 'd.txt', 'd', 'on')
    sh(repo, 'worktree', 'remove', other)
    writeFileSync(at('.env'), 'mine')
    await checkoutAndRebase(host, repo, 'older', 'side')
    expect([read('.env'), read('d.txt')]).toEqual(['mine', 'd'])
  })

  it('when a worktree’s commits that had it are squashed into one without', async () => {
    const other = join(dir, 'repo.feature')
    sh(repo, 'worktree', 'add', '-q', '-b', 'feature', other)
    force(other, '.env', 'once')
    sh(other, 'rm', '-q', '.env')
    commit(other, 'c.txt', 'c', 'stops tracking it')
    writeFileSync(join(other, '.env'), 'mine')
    diverge()
    const list = await listWorktrees(host, repo)
    const feature = list.worktrees.find((wt) => wt.branch === 'feature')
    if (!feature) throw new Error('no such worktree')
    await expect(mergeWorktree(host, list, feature, { squash: false, message: '' })).rejects.toThrow('.env')
    await mergeWorktree(host, list, feature, { squash: true, message: 'two' })
    expect([readFileSync(join(other, '.env'), 'utf8'), read('.env'), read('c.txt')]).toEqual(['mine', 'mine', 'c'])
  })

  it('when this branch has no commit yet', async () => {
    sh(repo, 'switch', '-q', '--orphan', 'empty')
    rmSync(at('.env'), { force: true })
    await mergeIntoCurrent(host, repo, 'empty', 'main')
    expect(sh(repo, 'rev-parse', 'HEAD')).toBe(sh(repo, 'rev-parse', 'main'))
  })

  it('when a forced checkout was told to replace it', async () => {
    await checkoutBranch(host, repo, 'side', 'force')
    expect(read('.env')).toBe('theirs')
  })
})
