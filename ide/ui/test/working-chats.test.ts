/* Another chat at work in a checkout, against real repositories: the page's
   actions leave its files alone. */

import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mount } from '../src/page/__tests__/bare-hooks'
import { useWorktreeOps, type WorktreeOps, type WorktreesPage } from '../src/page/use-worktree-ops'
import { refuseUnderAgents } from '../src/page/working-chats'
import { commit, env, host as gitHost, setAfterGit, sh } from './git-host'

vi.mock('react', async (original) => {
  const { hooks } = await import('../src/page/__tests__/bare-hooks')
  return {
    ...(await original<typeof import('react')>()),
    ...hooks,
    useSyncExternalStore: <T>(subscribe: (changed: () => void) => () => void, get: () => T) => {
      const [, read] = hooks.useState(0)
      hooks.useEffect(() => subscribe(() => read((count: number) => count + 1)), [])
      return get()
    },
  }
})

let dir: string
let repo: string
/** Chats at work, by title: the folder each is in. */
let working: Record<string, string>
/** What `session::list` does instead of answering. */
let broken: Error | null
/** So many questions for the chats are answered, the later ones aren't. */
let breakAfter: number
/** The folder that can't be looked up. */
let unanswered: string | null
let lists: number
/** Where the page is. */
let at: string

const host = {
  iii: {
    call: async (fn: string, payload: { status?: string; cursor?: string; limit?: number; path?: string }) => {
      if (fn === 'shell::workspace::validate' && payload.path === unanswered) throw new Error('timed out')
      if (fn !== 'session::list') return gitHost.iii.call(fn, payload)
      if (broken !== null) throw broken
      lists += 1
      if (lists > breakAfter) throw new Error('timed out')
      expect(payload.status).toBe('working')
      // One to a page.
      const all = Object.entries(working)
      const from = Number(payload.cursor ?? 0)
      return {
        sessions: all.slice(from, from + 1).map(([title, root]) => ({
          session_id: title,
          title,
          metadata: { fs_scope: { root }, ...(title.startsWith('Helper') ? { parent_session_id: 'One' } : {}) },
        })),
        ...(from + 1 < all.length ? { next_cursor: String(from + 1) } : {}),
      }
    },
  },
} as unknown as Host

const page = (): WorktreesPage => ({
  mounted: () => true,
  root: () => at,
  chatDir: () => null,
  sessionId: () => null,
  unsaved: () => [],
  turnActive: () => false,
  changed: () => {},
  moveIde: async (path) => {
    at = path
    return { moved: true, chatDir: null }
  },
  moveChat: () => false,
})

let view: { result: WorktreeOps; unmount(): void }
const until = async (what: () => boolean) => {
  await vi.waitFor(() => expect(what()).toBe(true), { timeout: 10_000, interval: 20 })
}
/** Asks for something in the menu; what the note says when it is over. */
async function ask(run: (ops: WorktreeOps) => void): Promise<string | null> {
  await until(() => view.result.list !== null)
  const before = view.result.epoch
  run(view.result)
  await until(() => view.result.epoch > before && !view.result.busy)
  return view.result.note
}
const branch = () => sh(repo, 'symbolic-ref', '--short', 'HEAD')

beforeEach(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), 'ide-chats-')))
  env.HOME = dir
  env.XDG_CONFIG_HOME = dir
  repo = join(dir, 'shop')
  sh(dir, 'init', '-q', '-b', 'main', repo)
  commit(repo, 'a.txt', 'a\n', 'one')
  sh(repo, 'branch', 'side')
  mkdirSync(join(repo, 'api'))
  working = {}
  broken = null
  breakAfter = Number.POSITIVE_INFINITY
  unanswered = null
  lists = 0
  at = repo
  view = mount(() => useWorktreeOps(host, repo, page()), {})
})

afterEach(() => {
  setAfterGit(null)
  view.unmount()
  rmSync(dir, { recursive: true, force: true })
})

describe('a chat that is not beside the page', () => {
  it('keeps its checkout as it is while it works, also from a subfolder', async () => {
    working = { 'Fix the login': join(repo, 'api') }
    const head = sh(repo, 'rev-parse', 'HEAD')
    for (const run of [
      (ops: WorktreeOps) => ops.checkout('side'),
      (ops: WorktreeOps) => ops.rebaseCurrent('side'),
      (ops: WorktreeOps) => ops.mergeIntoCurrent('side'),
      (ops: WorktreeOps) => ops.pullInto('origin/side', true),
      (ops: WorktreeOps) => ops.updateProject(),
      (ops: WorktreeOps) => ops.updateBranch('main'),
      (ops: WorktreeOps) => ops.mergeBranch('side', { squash: false, message: '' }),
    ]) {
      expect(await ask(run)).toContain('“Fix the login” is working in shop')
    }
    expect([branch(), sh(repo, 'rev-parse', 'HEAD')]).toEqual(['main', head])

    working = {}
    expect(await ask((ops) => ops.checkout('side'))).toBe('checked out side')
    expect(branch()).toBe('side')
  })

  it('keeps a worktree from being merged away, and a commit from being reverted', async () => {
    const other = join(dir, 'shop.feature')
    sh(repo, 'worktree', 'add', '-q', '-b', 'feature', other)
    commit(other, 'b.txt', 'b\n', 'two')
    view.result.reload()
    await until(() => (view.result.list?.worktrees.length ?? 0) === 2)
    const merge = () =>
      ask((ops) => {
        const wt = ops.list?.worktrees.find((entry) => entry.path === other)
        if (wt) ops.merge(wt, { squash: false, message: '' })
      })
    // At work in the one that goes, and in the one it goes into.
    for (const [folder, name] of [
      [other, 'shop.feature'],
      [repo, 'shop'],
    ]) {
      working = { 'Fix the login': folder }
      expect(await merge()).toBe(
        `merge failed: “Fix the login” is working in ${name}: try again when that is done, or stop it`,
      )
    }
    await expect(refuseUnderAgents(host, join(repo, 'api'))).rejects.toThrow('“Fix the login” is working in shop')
    await expect(refuseUnderAgents(host, other)).resolves.toBeUndefined()
    working = { 'Helper of a chat': repo }
    expect(await merge()).toContain('“Helper of a chat” (of another chat) is working in shop')
  })

  it('counts where its folder’s link leads', async () => {
    symlinkSync(repo, join(dir, 'link'))
    working = { 'Fix the login': join(dir, 'link', 'api') }
    expect(await ask((ops) => ops.checkout('side'))).toContain('“Fix the login” is working')
    expect(branch()).toBe('main')
  })

  it('keeps the checkout when nobody can say where its folder leads', async () => {
    symlinkSync(repo, join(dir, 'link'))
    const folder = join(dir, 'link', 'api')
    working = { 'Fix the login': folder }
    unanswered = folder
    expect(await ask((ops) => ops.checkout('side'))).toBe(
      `checkout failed: could not see where “Fix the login” is working (${folder}): timed out`,
    )
    expect(branch()).toBe('main')
  })

  it('stops an update when it begins to work during the fetch', async () => {
    sh(dir, 'clone', '-q', '--bare', repo, join(dir, 'origin.git'))
    sh(repo, 'remote', 'add', 'origin', join(dir, 'origin.git'))
    sh(repo, 'fetch', '-q', 'origin')
    sh(repo, 'branch', '-q', '--set-upstream-to=origin/main', 'main')
    const old = sh(repo, 'rev-parse', 'HEAD')
    commit(repo, 'a.txt', 'new\n', 'two')
    sh(repo, 'push', '-q', 'origin', 'main')
    sh(repo, 'reset', '-q', '--hard', old)
    setAfterGit((args) => {
      if (args.includes('fetch')) working = { 'Fix the login': repo }
    })
    expect(await ask((ops) => ops.updateBranch('main'))).toContain('“Fix the login” is working in shop')
    expect(sh(repo, 'rev-parse', 'HEAD')).toBe(old)

    setAfterGit(null)
    working = {}
    expect(await ask((ops) => ops.updateBranch('main'))).toContain('updated main to origin/main')
  })

  it('is no reason in another folder, nor in a worktree below this one', async () => {
    const below = join(repo, '.worktrees', 'feature')
    sh(repo, 'worktree', 'add', '-q', '-b', 'feature', below)
    working = { Elsewhere: dir, 'Next door': join(dir, 'shop-2'), 'Below it': below }
    expect(await ask((ops) => ops.checkout('side'))).toBe('checked out side')
  })

  it('keeps the worktree it works in', async () => {
    const other = join(dir, 'shop.feature')
    sh(repo, 'worktree', 'add', '-q', '-b', 'feature', other)
    working = { One: other, Two: other, Three: join(other, 'api'), 'Helper of One': other }
    view.result.reload()
    await until(() => (view.result.list?.worktrees.length ?? 0) === 2)
    const removal = async () => {
      const wt = view.result.list?.worktrees.find((entry) => entry.path === other)
      if (wt === undefined) throw new Error('no such worktree')
      view.result.askRemoveMany([wt])
      await until(() => view.result.removingMany !== null)
      return ask((ops) => ops.confirmRemoveMany())
    }
    expect(await removal()).toContain('“One” and 2 more chats are working in shop.feature')
    expect(existsSync(other)).toBe(true)

    // The page is in it, and moves out before the last look at the chats:
    // it comes back when they can't be asked any more.
    working = {}
    at = other
    lists = 0
    breakAfter = 1
    expect(await removal()).toContain('kept shop.feature: timed out')
    expect([at, existsSync(other)]).toEqual([other, true])
    breakAfter = Number.POSITIVE_INFINITY
    at = repo
    expect(await removal()).toBe('removed 1 worktree')
    expect(existsSync(other)).toBe(false)
  })
})

it('changes nothing when the chats can’t be asked for, and goes on where there are none', async () => {
  broken = new Error('timed out')
  expect(await ask((ops) => ops.checkout('side'))).toBe('checkout failed: timed out')
  expect(branch()).toBe('main')
  broken = Object.assign(new Error('Function not found: session::list'), { code: 'function_not_found' })
  expect(await ask((ops) => ops.checkout('side'))).toBe('checked out side')
})
