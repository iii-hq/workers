import { describe, expect, it } from 'vitest'
import {
  isWorktreeAvailable,
  WORKTREE_WATCH_FN,
  WORKTREE_WORKER_NAME,
} from './use-worktree-status'

describe('worktree presence probe wiring', () => {
  it('probes the worktree worker with its own watch handler id', () => {
    expect(WORKTREE_WORKER_NAME).toBe('worktree')
    // Must be unique per presence probe so the browser-local workers-changed
    // handlers never collide (shell uses ade::shell-watch).
    expect(WORKTREE_WATCH_FN).toBe('ade::worktree-watch')
  })

  it('gates on both presence and the initial probe settling', () => {
    expect(
      isWorktreeAvailable({ present: true, loading: false, answered: true }),
    ).toBe(true)
    expect(
      isWorktreeAvailable({ present: true, loading: true, answered: true }),
    ).toBe(false)
    expect(
      isWorktreeAvailable({ present: false, loading: false, answered: true }),
    ).toBe(false)
  })
})
