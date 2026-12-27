import { expect, it } from 'vitest'
import {
  parseGlobalWorktrees,
  worktreeNotice,
  worktreeStart,
} from './chat-worktree'

const made = {
  path: '/w/acme.chat-1',
  folder: '/w/acme.chat-1/web',
  branch: 'chat-1',
  base: 'origin/main',
}

it('lets the project decide, and the global setting where it inherits', () => {
  const on = { newChats: true, fromRemote: true }
  const off = { newChats: false, fromRemote: true }
  expect(worktreeStart(on, null)).toEqual({ fromRemote: true })
  expect(worktreeStart(off, null)).toBeNull()
  // A chat can ask for one of its own, where the harness knows of them.
  expect(worktreeStart(off, null, true)).toEqual({ fromRemote: true })
  expect(worktreeStart(null, null, true)).toBeNull()
  expect(worktreeStart(on, { worktree: { mode: 'off' } })).toBeNull()
  expect(
    worktreeStart({ ...off, fromRemote: false }, { worktree: { mode: 'on' } }),
  ).toEqual({ fromRemote: false })
  expect(worktreeStart(on, { worktree: 'nonsense' })).toEqual({
    fromRemote: true,
  })
  // A harness without the setting: no worktrees, whatever a record says.
  expect(parseGlobalWorktrees({})).toBeNull()
  expect(worktreeStart(null, { worktree: { mode: 'on' } })).toBeNull()
})

it('says where the chat works, and what the worker had to say', () => {
  expect(worktreeNotice(made)).toBe(
    'this chat works in its own worktree /w/acme.chat-1/web, on branch chat-1, from origin/main.',
  )
  expect(
    worktreeNotice({ ...made, note: 'origin could not be reached.' }),
  ).toMatch(/origin could not be reached\.$/)
})
