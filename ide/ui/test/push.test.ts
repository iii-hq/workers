/* Where Push and Commit and Push send a branch, against a real git with
   real remotes. */

import { mkdtempSync, realpathSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { newBranchHere } from '../src/page/branch-actions'
import { gitPush } from '../src/page/push'
import { listWorktrees, pushBranch, pushTarget } from '../src/page/worktrees'
import { commit, env, host, sh } from './git-host'

let dir: string
let repo: string

const at = (name: string) => join(dir, `${name}.git`)
const tip = (where: string, ref: string) => sh(where, 'rev-parse', ref)
const branches = (remote: string) => sh(at(remote), 'for-each-ref', '--format=%(refname:short)', 'refs/heads')

function addRemote(name: string) {
  sh(dir, 'clone', '-q', '--bare', repo, at(name))
  sh(repo, 'remote', 'add', name, at(name))
  sh(repo, 'fetch', '-q', name)
}

/** Push from the menu: its target, then the push. */
async function push(branch: string) {
  const list = await listWorktrees(host, repo)
  const target = await pushTarget(host, list, branch)
  await pushBranch(host, list, branch, target)
  return target
}

beforeEach(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), 'ide-push-')))
  env.HOME = dir
  env.XDG_CONFIG_HOME = dir
  repo = join(dir, 'repo')
  sh(dir, 'init', '-q', '-b', 'main', repo)
  commit(repo, 'a.txt', 'a\n', 'one')
})

afterEach(() => rmSync(dir, { recursive: true, force: true }))

describe('a branch made from a remote one', () => {
  let main: string

  beforeEach(async () => {
    addRemote('origin')
    main = tip(at('origin'), 'main')
    await newBranchHere(host, repo, 'feature', 'origin/main')
    expect(sh(repo, 'rev-parse', '--abbrev-ref', 'feature@{upstream}')).toBe('origin/main')
    commit(repo, 'b.txt', 'b\n', 'two')
  })

  it('goes to a branch of its own, never into the one it was made from', async () => {
    const target = await push('feature')
    expect(target).toMatchObject({ name: 'origin/feature', setUpstream: false, ahead: null, tracks: 'origin/main' })
    expect(tip(at('origin'), 'main')).toBe(main)
    expect(tip(at('origin'), 'feature')).toBe(tip(repo, 'feature'))
    expect(sh(repo, 'rev-parse', '--abbrev-ref', 'feature@{upstream}')).toBe('origin/main')

    commit(repo, 'c.txt', 'c\n', 'three')
    expect(await push('feature')).toMatchObject({ name: 'origin/feature', ahead: 1 })
    expect(tip(at('origin'), 'main')).toBe(main)
  })

  it('goes there with Commit and Push too, which says where', async () => {
    expect(await gitPush(host, repo)).toBe('origin/feature')
    expect(tip(at('origin'), 'feature')).toBe(tip(repo, 'feature'))
    expect(tip(at('origin'), 'main')).toBe(main)
  })

  it('goes into its upstream when the person has set push.default so', async () => {
    sh(repo, 'config', 'push.default', 'upstream')
    expect(await push('feature')).toMatchObject({ name: 'origin/main', ahead: 1, tracks: null })
    expect(tip(at('origin'), 'main')).toBe(tip(repo, 'feature'))
  })
})

describe('a branch that tracks a local one', () => {
  it('goes to the remote and leaves the local one alone', async () => {
    addRemote('origin')
    const main = tip(repo, 'main')
    sh(repo, 'switch', '-q', '--track', '-c', 'feature', 'main')
    commit(repo, 'b.txt', 'b\n', 'two')
    expect(await push('feature')).toMatchObject({ name: 'origin/feature', tracks: 'main' })
    expect(tip(repo, 'main')).toBe(main)
  })
})

describe('several remotes', () => {
  beforeEach(() => {
    addRemote('fork')
    addRemote('upstream')
    sh(repo, 'switch', '-q', '-c', 'feature')
    commit(repo, 'b.txt', 'b\n', 'two')
  })

  it('are never guessed between', async () => {
    const list = await listWorktrees(host, repo)
    await expect(pushTarget(host, list, 'feature')).rejects.toThrow(
      /several remotes \(fork, upstream\).*remote\.pushDefault/,
    )
    await expect(gitPush(host, repo)).rejects.toThrow(/several remotes/)
    expect([branches('fork'), branches('upstream')]).toEqual(['main', 'main'])
  })

  it('are told apart by the settings, the branch’s own first', async () => {
    sh(repo, 'config', 'remote.pushDefault', 'upstream')
    expect(await push('feature')).toMatchObject({ name: 'upstream/feature', setUpstream: true })
    sh(repo, 'config', 'branch.feature.pushRemote', 'fork')
    expect(await push('feature')).toMatchObject({ name: 'fork/feature', tracks: 'upstream/feature' })
    expect(tip(at('fork'), 'feature')).toBe(tip(repo, 'feature'))
  })
})

describe('a pull request of somebody’s fork, whose remote is an address', () => {
  /** As `gh pr checkout` leaves it. */
  function checkOut(branch: string, theirs: string) {
    sh(repo, 'switch', '-q', '-c', branch)
    sh(repo, 'config', `branch.${branch}.remote`, `file://${at('theirs')}`)
    sh(repo, 'config', `branch.${branch}.merge`, `refs/heads/${theirs}`)
    commit(repo, 'b.txt', `${branch}\n`, 'two')
  }

  beforeEach(() => {
    addRemote('origin')
    addRemote('theirs')
    sh(repo, 'remote', 'remove', 'theirs')
  })

  it('goes to the pull request’s branch, not to origin', async () => {
    checkOut('alice/main', 'main')
    expect(await push('alice/main')).toMatchObject({ name: `main at file://${at('theirs')}`, setUpstream: false })
    expect(tip(at('theirs'), 'main')).toBe(tip(repo, 'alice/main'))
    expect(branches('origin')).toBe('main')
    expect(sh(repo, 'config', 'branch.alice/main.merge')).toBe('refs/heads/main')
  })

  it('never makes a new branch there with Commit and Push', async () => {
    checkOut('alice/main', 'main')
    await expect(gitPush(host, repo)).rejects.toThrow(/does not match/)
    expect(branches('theirs')).toBe('main')
    checkOut('patch-1', 'patch-1')
    expect(await gitPush(host, repo)).toBeNull()
    expect(tip(at('theirs'), 'patch-1')).toBe(tip(repo, 'patch-1'))
  })
})

it('sets the upstream of a branch that has none', async () => {
  addRemote('team')
  sh(repo, 'switch', '-q', '-c', 'feature')
  expect(await gitPush(host, repo)).toBe('team/feature')
  expect(sh(repo, 'rev-parse', '--abbrev-ref', 'feature@{upstream}')).toBe('team/feature')
  // From here on git knows by itself.
  commit(repo, 'b.txt', 'b\n', 'two')
  expect(await gitPush(host, repo)).toBeNull()
  expect(tip(at('team'), 'feature')).toBe(tip(repo, 'feature'))
})

it('reports any other failure as git says it', async () => {
  addRemote('origin')
  sh(repo, 'branch', '--set-upstream-to=origin/main', 'main')
  commit(repo, 'b.txt', 'b\n', 'two')
  sh(repo, 'push', '-q', 'origin', 'main')
  sh(repo, 'reset', '-q', '--hard', 'HEAD~1')
  commit(repo, 'c.txt', 'c\n', 'another two')
  await expect(gitPush(host, repo)).rejects.toThrow(/rejected/)
})

it('pushes a new branch that has the name of a tag', async () => {
  addRemote('origin')
  sh(repo, 'tag', 'v2')
  sh(repo, 'switch', '-q', '-c', 'v2')
  commit(repo, 'b.txt', 'b\n', 'two')
  expect(await gitPush(host, repo)).toBe('origin/v2')
  expect(tip(at('origin'), 'refs/heads/v2')).toBe(tip(repo, 'refs/heads/v2'))
})

describe('a branch that tracks what is not fetched here', () => {
  const settings = () => sh(repo, 'config', '--get-regexp', '^branch\\.')

  it.each(['refs/pull/12/head', 'refs/heads/next'])('keeps tracking %s', async (followed) => {
    addRemote('origin')
    sh(repo, 'config', 'remote.origin.fetch', '+refs/heads/main:refs/remotes/origin/main')
    sh(repo, 'switch', '-q', '-c', 'pr-12')
    sh(repo, 'config', 'branch.pr-12.remote', 'origin')
    sh(repo, 'config', 'branch.pr-12.merge', followed)
    commit(repo, 'b.txt', 'b\n', 'two')
    const before = settings()
    // git asks, and nobody has seen where it would go.
    await expect(gitPush(host, repo)).rejects.toThrow(/does not match/)
    expect(branches('origin')).toBe('main')

    // The menu shows it first.
    const name = followed.replace(/^refs\/(heads\/)?/, '')
    expect(await push('pr-12')).toMatchObject({ name: 'origin/pr-12', setUpstream: false, tracks: name })
    expect(tip(at('origin'), 'pr-12')).toBe(tip(repo, 'pr-12'))
    expect(settings()).toBe(before)
  })
})
