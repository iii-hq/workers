import { beforeEach, expect, it, vi } from 'vitest'
import { restorableBranch, restoreWorktree } from './worktree-restore'

const mocks = vi.hoisted(() => ({ call: vi.fn(), registered: true }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async (id: string, payload: { include_internal?: boolean }) => {
      if (id !== 'engine::functions::list') return mocks.call(id, payload)
      // As the engine does: an internal function is only there when asked for.
      const shown = mocks.registered && payload.include_internal === true
      return {
        functions: shown ? [{ function_id: 'shell::worktree::restore' }] : [],
      }
    },
  }),
}))

const FOLDER = '/work/shop.chat-1/web'
const refusal = (code: string) =>
  new Error(`handler error: {"code":"${code}","message":"why"}`)

beforeEach(() => {
  mocks.registered = true
  mocks.call.mockReset().mockResolvedValue({ folder: FOLDER, branch: 'chat-1' })
})

it('looks without making anything, and makes it when asked to', async () => {
  expect(await restorableBranch(FOLDER)).toBe('chat-1')
  expect(mocks.call.mock.calls[0]?.[1]).toEqual({ path: FOLDER, dry_run: true })
  expect((await restoreWorktree(FOLDER))?.folder).toBe(FOLDER)
  expect(mocks.call.mock.calls[1]?.[1]).toEqual({
    path: FOLDER,
    dry_run: false,
  })
})

it('has nothing to bring back where the worker knows of none, or is older', async () => {
  mocks.call.mockRejectedValue(refusal('S223'))
  expect(await restoreWorktree(FOLDER)).toBeNull()
  mocks.registered = false
  mocks.call.mockReset()
  expect(await restoreWorktree(FOLDER)).toBeNull()
  expect(mocks.call).not.toHaveBeenCalled()
})

it('says why one that is known did not come back', async () => {
  mocks.call.mockRejectedValue(refusal('S210'))
  await expect(restoreWorktree(FOLDER)).rejects.toThrow('why')
  expect(await restorableBranch(FOLDER)).toBeNull()
})
