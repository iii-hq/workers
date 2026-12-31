import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  fetchWorkspaceLayout,
  layoutRevision,
  setWorkspaceLayout,
  WORKSPACE_GET_FUNCTION_ID,
  WORKSPACE_SET_FUNCTION_ID,
} from './workspace-layout'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))
const call = vi.fn()
beforeEach(() => {
  call.mockReset()
  vi.mocked(getIiiClient).mockResolvedValue({ call } as unknown as Awaited<
    ReturnType<typeof getIiiClient>
  >)
})

describe('workspace layout transport', () => {
  it('talks to the ADE worker store, never the configuration entry', () => {
    expect(WORKSPACE_GET_FUNCTION_ID).toBe('ade::workspace::get')
    expect(WORKSPACE_SET_FUNCTION_ID).toBe('ade::workspace::set')
  })

  it('reads and replaces the whole document through ade::workspace::*', async () => {
    const stored = {
      tabs: [{ id: 'tab-home', columns: 2, screens: ['chat', 'traces'] }],
      activeTabId: 'tab-home',
    }
    call.mockImplementation(async (fn) => {
      if (fn === 'ade::workspace::get')
        return { value: stored, path: '/proj/data/ade/workspace.json' }
      return { ok: true }
    })
    expect(await fetchWorkspaceLayout()).toEqual(stored)
    await setWorkspaceLayout(
      { ...stored, activeTabId: 'tab-2' },
      { ...stored, revision: 4 },
    )
    expect(call).toHaveBeenCalledWith('ade::workspace::get', {})
    // The revision guarded is the one the change was computed from.
    expect(call).toHaveBeenCalledWith('ade::workspace::set', {
      value: { ...stored, activeTabId: 'tab-2' },
      expected_revision: 4,
    })
    expect(
      call.mock.calls.some(([fn]) => String(fn).startsWith('configuration::')),
    ).toBe(false)
  })

  it('answers {} for an empty store and null when the worker lacks the function', async () => {
    call.mockResolvedValueOnce({ value: {}, path: '' })
    expect(await fetchWorkspaceLayout()).toEqual({})

    // The SDK rejects with a plain object, not with an Error.
    call.mockRejectedValueOnce({
      code: 'function_not_found',
      message: 'no such function',
    })
    expect(await fetchWorkspaceLayout()).toBeNull()
    call.mockRejectedValue(new Error('function_not_found'))
    expect(await fetchWorkspaceLayout()).toBeNull()
    await expect(setWorkspaceLayout({}, {})).rejects.toThrow(
      'function_not_found',
    )
  })

  it('reads a missing or malformed revision as 0', () => {
    expect(layoutRevision({ revision: 7 })).toBe(7)
    for (const revision of [undefined, '7', -1, 1.5, null]) {
      expect(layoutRevision({ revision })).toBe(0)
    }
  })

  it('propagates other failures so the writer can retry on the next poll', async () => {
    call.mockRejectedValue(new Error('WORKSPACE_UNAVAILABLE: disk full'))
    await expect(fetchWorkspaceLayout()).rejects.toThrow(
      'WORKSPACE_UNAVAILABLE',
    )
  })
})
