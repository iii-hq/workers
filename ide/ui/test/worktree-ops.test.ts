/* What a view says after it made a worktree, against a real git. */

import { mkdirSync, mkdtempSync, realpathSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import type { Host } from '@iii-dev/console-ui'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useWorktreeOps, type WorktreeOps, type WorktreesPage } from '../src/page/use-worktree-ops'
import { commit, env, host, sh } from './git-host'

// A server render runs no effects and wants a server's snapshot of a store.
vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  useEffect: (run: () => void) => void run(),
  useSyncExternalStore: (_watch: unknown, read: () => unknown) => read(),
}))

const NOTE = 'origin could not be reached, so it starts from what is here.'
let dir: string
let repo: string

beforeEach(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), 'ide-worktree-ops-')))
  env.HOME = dir
  env.XDG_CONFIG_HOME = dir
  repo = join(dir, 'repo')
  mkdirSync(repo)
  sh(dir, 'init', '-q', '-b', 'main', repo)
  commit(repo, 'base.txt', 'base\n', 'base')
})

afterEach(() => rmSync(dir, { recursive: true, force: true }))

/** Makes `branch` from a view whose page moves in or not, and gives back what the view says then. */
async function said(branch: string, moved: boolean, note?: string): Promise<string | null> {
  const call = async (...args: Parameters<Host['iii']['call']>) => {
    const made = await host.iii.call<object>(...args)
    return args[0] === 'shell::worktree::create' && note !== undefined ? { ...made, note } : made
  }
  const answering = { ...host, iii: { ...host.iii, call } } as Host
  const page: WorktreesPage = {
    mounted: () => true,
    root: () => repo,
    chatDir: () => null,
    sessionId: () => 's1',
    unsaved: () => [],
    turnActive: () => false,
    changed: () => {},
    moveIde: async () => ({ moved, chatDir: null }),
    moveChat: () => true,
  }
  const look = () => {
    let ops: WorktreeOps | undefined
    const View = () => {
      ops = useWorktreeOps(answering, repo, page)
      return null
    }
    renderToStaticMarkup(createElement(View))
    if (ops === undefined) throw new Error('not rendered')
    return ops
  }
  await vi.waitFor(() => expect(look().list).not.toBeNull(), 5000)
  const before = look()
  before.create(branch)
  await vi.waitFor(() => expect(look().epoch).toBe(before.epoch + 1), 5000)
  return look().note
}

it('says what the worker noted about a new worktree, whether the page moved in or not', async () => {
  expect(await said('a', true, NOTE)).toBe(NOTE)
  expect(await said('b', false, NOTE)).toBe(`created repo.b; it stayed where it was. ${NOTE}`)
  expect(await said('c', true)).toBeNull()
  expect(await said('d', false)).toBe('created repo.d; it stayed where it was')
})
