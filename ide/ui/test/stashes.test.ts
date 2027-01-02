/* The Stash tab's verbs against a real git: another worktree adds to the same
   list while the person decides. Outside `src` because it drives git through
   node APIs (see git-host.ts). */

import { mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, it } from 'vitest'
import { checkoutBranch } from '../src/page/branch-actions'
import { gitStashApply, gitStashBranch, gitStashClear, gitStashDrop, gitStashPush } from '../src/page/git-actions'
import { gitStashList } from '../src/page/git-log'
import { commit, env, host, setAfterGit, sh } from './git-host'

let dir: string
let repo: string
/** Another worktree, with an agent in it. */
let other: string

const stash = (cwd: string, content: string) => {
  writeFileSync(join(cwd, 'a.txt'), content)
  sh(cwd, 'stash', 'push', '-q', '-m', content)
}
const messages = async () => (await gitStashList(host, repo)).map((entry) => entry.message)
const file = () => readFileSync(join(repo, 'a.txt'), 'utf8')

beforeEach(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), 'ide-stashes-')))
  env.HOME = dir
  env.XDG_CONFIG_HOME = dir
  repo = join(dir, 'repo')
  other = join(dir, 'other')
  sh(dir, 'init', '-q', '-b', 'main', repo)
  commit(repo, 'a.txt', 'base', 'base')
  sh(repo, 'branch', 'side')
  sh(repo, 'worktree', 'add', '-q', '-b', 'agent', other)
})

afterEach(() => {
  setAfterGit(null)
  rmSync(dir, { recursive: true, force: true })
})

it('acts on the stash that was shown, not on the one that has its number now', async () => {
  stash(repo, 'old')
  stash(repo, 'mine')
  const [mine, old] = await gitStashList(host, repo)
  stash(other, 'the agent’s')

  await gitStashDrop(host, repo, old.sha)
  expect(await messages()).toEqual(['the agent’s', 'mine'])
  await gitStashApply(host, repo, mine.sha, true)
  expect([file(), await messages()]).toEqual(['mine', ['the agent’s']])
  await expect(gitStashDrop(host, repo, mine.sha)).rejects.toThrow('no longer there')
  expect(await messages()).toEqual(['the agent’s'])
})

it('puts back another stash that got its number in the last moment', async () => {
  stash(repo, 'old')
  const [old] = await gitStashList(host, repo)
  setAfterGit((args) => {
    if (!args.includes('list')) return
    setAfterGit(null)
    stash(other, 'the agent’s')
  })
  await gitStashDrop(host, repo, old.sha)
  expect(await messages()).toEqual(['the agent’s'])
})

it('says how to bring that one back when it cannot', async () => {
  stash(repo, 'old')
  const [old] = await gitStashList(host, repo)
  let lost = ''
  setAfterGit((args) => {
    if (args[1] === 'list') {
      stash(other, 'the agent’s')
      lost = sh(repo, 'rev-parse', 'refs/stash')
    }
    // Somebody else's git is at the list just then.
    if (args[1] === 'drop') {
      setAfterGit(null)
      writeFileSync(join(repo, '.git/refs/stash.lock'), '')
    }
  })
  const failed = await gitStashDrop(host, repo, old.sha).then(
    () => '',
    (error: Error) => error.message,
  )
  rmSync(join(repo, '.git/refs/stash.lock'))
  const command = /git stash store ([0-9a-f]{40})/.exec(failed)
  expect(command?.[1]).toBe(lost)
  sh(repo, 'stash', 'store', lost)
  expect(await gitStashList(host, repo)).toHaveLength(2)
})

it('clears the stashes that were shown, and none that came after', async () => {
  const ids = async () => (await gitStashList(host, repo)).map((entry) => entry.sha)
  stash(repo, 'old')
  stash(repo, 'mine')
  const shown = await ids()
  const refused = () => expect(gitStashClear(host, repo, shown)).rejects.toThrow('the stashes changed meanwhile')
  stash(other, 'the agent’s')
  await refused()
  // Also when it comes after the look at the list.
  await gitStashDrop(host, repo, (await ids())[0])
  setAfterGit((args) => {
    if (args[1] !== 'list') return
    setAfterGit(null)
    stash(other, 'later')
  })
  await refused()
  expect(await messages()).toEqual(['later', 'mine', 'old'])

  await gitStashClear(host, repo, await ids())
  expect(await messages()).toEqual([])
})

it('starts a branch from the stash that was shown', async () => {
  stash(repo, 'mine')
  const [mine] = await gitStashList(host, repo)
  stash(other, 'the agent’s')
  await gitStashBranch(host, repo, 'next', mine.sha)
  expect([sh(repo, 'symbolic-ref', '--short', 'HEAD'), file()]).toEqual(['next', 'mine'])
  expect(await messages()).toEqual(['the agent’s'])
})

// Before the switch, or right after its own stash was made.
it.each(['switch', 'push'])('brings back its own changes when another comes after the %s', async (verb) => {
  writeFileSync(join(repo, 'a.txt'), 'mine')
  setAfterGit((args) => {
    if (!args.includes(verb)) return
    setAfterGit(null)
    // The same words: another worktree on its way to the same place.
    stash(other, 'smart checkout: side')
  })
  await checkoutBranch(host, repo, 'side', 'smart')
  expect([sh(repo, 'symbolic-ref', '--short', 'HEAD'), file()]).toEqual(['side', 'mine'])
  expect(await messages()).toEqual(['smart checkout: side'])
})

it('tells a stash whose message is git’s word for none from none', async () => {
  const request = { message: 'No local changes to save', includeUntracked: true }
  expect(await gitStashPush(host, repo, request)).toBe(false)
  writeFileSync(join(repo, 'a.txt'), 'mine')
  expect(await gitStashPush(host, repo, request)).toBe(true)
})

it('leaves the stashes alone when a smart checkout has nothing to set aside', async () => {
  stash(repo, 'old')
  await checkoutBranch(host, repo, 'side', 'smart')
  expect([sh(repo, 'symbolic-ref', '--short', 'HEAD'), file(), await messages()]).toEqual(['side', 'base', ['old']])
})
