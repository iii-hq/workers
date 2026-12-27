import { beforeEach, describe, expect, it, vi } from 'vitest'
import { HARNESS_FOLDERS_LIST_FUNCTION_ID } from '@/lib/backend/folders'
import {
  activateWorkingDir,
  errMsg,
  fetchDefaultWorkingDir,
  fetchNewChatWorkingDir,
  fetchSharedFolders,
  HARNESS_FILESYSTEM_INFO_FUNCTION_ID,
  resetDefaultWorkingDirForTests,
  validateWorkspaceDir,
  WORKSPACE_VALIDATE_FUNCTION_ID,
  workingDirRecoveryNotice,
} from './working-dir'

const callMock = vi.fn()

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: callMock }),
}))

// The shell presence gate reads the function catalog through the same client;
// these tests exercise the working-dir plumbing with shell present.
vi.mock('@/lib/function-presence', () => ({
  functionRegistered: async () => true,
}))
// The folder catalogue is `harness::folders` on this engine (read with
// internal functions, D37).
vi.mock('@/lib/chat-capabilities', () => ({
  getChatCapabilities: () => ({ loaded: true, folders: true }),
  refreshChatCapabilities: async () => ({ loaded: true, folders: true }),
}))

beforeEach(() => {
  callMock.mockReset()
  resetDefaultWorkingDirForTests()
})

describe('errMsg', () => {
  it('unwraps the innermost nested handler message', () => {
    const raw =
      'handler error: {"code":"C211","message":"not found or denied: /gone"}'
    expect(errMsg(new Error(raw))).toBe('not found or denied: /gone')
  })

  it('falls back to the raw message when nothing nests', () => {
    expect(errMsg(new Error('plain failure'))).toBe('plain failure')
  })
})

describe('validateWorkspaceDir', () => {
  it('returns the worker-echoed canonical path', async () => {
    callMock.mockResolvedValueOnce({ path: '/real/project' })
    const res = await validateWorkspaceDir('/link/project')
    expect(res).toEqual({ ok: true, path: '/real/project' })
    expect(callMock).toHaveBeenCalledWith(WORKSPACE_VALIDATE_FUNCTION_ID, {
      path: '/link/project',
    })
  })

  it('maps a rejection to ok:false with the unwrapped message', async () => {
    callMock.mockRejectedValueOnce({
      message: 'handler error: {"code":"S212","message":"not a directory"}',
    })
    const res = await validateWorkspaceDir('/gone')
    expect(res).toEqual({ ok: false, error: 'not a directory', code: 'S212' })
  })
})

describe('fetchSharedFolders', () => {
  it('has the folder as it is set and as the shell resolves it', async () => {
    callMock
      .mockResolvedValueOnce({ default_root: '/srv/link' })
      .mockResolvedValueOnce({ path: '/data/stack' })
    await expect(fetchSharedFolders()).resolves.toEqual([
      '/srv/link',
      '/data/stack',
    ])
  })

  it('has the one spelling when the folder is gone, and none while the shell is away', async () => {
    callMock
      .mockResolvedValueOnce({ default_root: '/gone' })
      .mockRejectedValueOnce({ code: 'S211', message: 'not found' })
    await expect(fetchSharedFolders()).resolves.toEqual(['/gone'])
    callMock
      .mockResolvedValueOnce({ default_root: '/srv/link' })
      .mockRejectedValueOnce(new Error('timed out'))
    await expect(fetchSharedFolders()).rejects.toThrow('timed out')
  })

  it('is empty when chats share none, and no answer without the harness', async () => {
    callMock.mockResolvedValueOnce({ default_root: null })
    await expect(fetchSharedFolders()).resolves.toEqual([])
    callMock.mockRejectedValueOnce(new Error('away'))
    await expect(fetchSharedFolders()).rejects.toThrow('away')
  })
})

describe('fetchDefaultWorkingDir', () => {
  it('resolves the harness default and stores the shell-canonical path', async () => {
    callMock
      .mockResolvedValueOnce({ default_root: '/work/stack' })
      .mockResolvedValueOnce({ path: '/work/stack-canonical' })
    await expect(fetchDefaultWorkingDir()).resolves.toBe(
      '/work/stack-canonical',
    )
    expect(callMock).toHaveBeenNthCalledWith(
      1,
      HARNESS_FILESYSTEM_INFO_FUNCTION_ID,
      {},
    )
    expect(callMock).toHaveBeenNthCalledWith(
      2,
      WORKSPACE_VALIDATE_FUNCTION_ID,
      { path: '/work/stack' },
    )
  })

  it('caches the resolution for the page lifetime', async () => {
    callMock
      .mockResolvedValueOnce({ default_root: '/work/stack' })
      .mockResolvedValueOnce({ path: '/work/stack' })
    await fetchDefaultWorkingDir()
    await fetchDefaultWorkingDir()
    expect(callMock).toHaveBeenCalledTimes(2)
  })

  it('is null when the harness reports no default (defaulting off)', async () => {
    callMock.mockResolvedValueOnce({ default_root: null })
    await expect(fetchDefaultWorkingDir()).resolves.toBeNull()
    expect(callMock).toHaveBeenCalledTimes(1)
  })

  it('is null when the shell rejects the harness default', async () => {
    callMock
      .mockResolvedValueOnce({ default_root: '/vm/only/path' })
      .mockRejectedValueOnce({
        message: 'handler error: {"code":"S212","message":"not a directory"}',
      })
    await expect(fetchDefaultWorkingDir()).resolves.toBeNull()
  })

  it('is null when the harness function is missing (older harness)', async () => {
    callMock.mockRejectedValueOnce({ message: 'function not found' })
    await expect(fetchDefaultWorkingDir()).resolves.toBeNull()
  })

  it('asks again after the harness was unreachable (stack still starting)', async () => {
    callMock
      .mockRejectedValueOnce({ message: 'function not found' })
      .mockResolvedValueOnce({ default_root: '/work/stack' })
      .mockResolvedValueOnce({ path: '/work/stack' })
    await expect(fetchDefaultWorkingDir()).resolves.toBeNull()
    await expect(fetchDefaultWorkingDir()).resolves.toBe('/work/stack')
    // Then cached: no further calls.
    await expect(fetchDefaultWorkingDir()).resolves.toBe('/work/stack')
    expect(callMock).toHaveBeenCalledTimes(3)
  })

  it('caches a definite "no default" answer', async () => {
    callMock.mockResolvedValueOnce({ default_root: null })
    await fetchDefaultWorkingDir()
    await fetchDefaultWorkingDir()
    expect(callMock).toHaveBeenCalledTimes(1)
  })
})

describe('fetchNewChatWorkingDir', () => {
  it('prefers the most recently used saved folder, shell-canonical', async () => {
    callMock
      .mockResolvedValueOnce({
        projects: [
          { path: '/work/latest', name: 'latest', last_used_at: 20 },
          { path: '/work/older', name: 'older', last_used_at: 10 },
        ],
      })
      .mockResolvedValueOnce({ path: '/work/latest-canonical' })
    await expect(fetchNewChatWorkingDir()).resolves.toBe(
      '/work/latest-canonical',
    )
    expect(callMock).toHaveBeenNthCalledWith(
      1,
      HARNESS_FOLDERS_LIST_FUNCTION_ID,
      {},
    )
    expect(callMock).toHaveBeenNthCalledWith(
      2,
      WORKSPACE_VALIDATE_FUNCTION_ID,
      { path: '/work/latest' },
    )
    expect(callMock).toHaveBeenCalledTimes(2)
  })

  it('falls back to the stack default when the catalog is empty', async () => {
    callMock
      .mockResolvedValueOnce({ projects: [] })
      .mockResolvedValueOnce({ default_root: '/work/stack' })
      .mockResolvedValueOnce({ path: '/work/stack' })
    await expect(fetchNewChatWorkingDir()).resolves.toBe('/work/stack')
    expect(callMock).toHaveBeenNthCalledWith(
      2,
      HARNESS_FILESYSTEM_INFO_FUNCTION_ID,
      {},
    )
  })

  it('falls back to the stack default when the last-used project is gone', async () => {
    callMock
      .mockResolvedValueOnce({
        projects: [{ path: '/work/gone', name: 'gone', last_used_at: 1 }],
      })
      .mockRejectedValueOnce({
        message:
          'handler error: {"code":"S211","message":"not found or not accessible"}',
      })
      .mockResolvedValueOnce({ default_root: '/work/stack' })
      .mockResolvedValueOnce({ path: '/work/stack' })
    await expect(fetchNewChatWorkingDir()).resolves.toBe('/work/stack')
  })

  it('falls back to the stack default when the catalog function is missing', async () => {
    callMock
      .mockRejectedValueOnce({ message: 'function not found' })
      .mockResolvedValueOnce({ default_root: '/work/stack' })
      .mockResolvedValueOnce({ path: '/work/stack' })
    await expect(fetchNewChatWorkingDir()).resolves.toBe('/work/stack')
  })
})

describe('activateWorkingDir', () => {
  it('keeps a valid saved directory and its canonical path', async () => {
    callMock.mockResolvedValueOnce({ path: '/real/project' })

    await expect(activateWorkingDir('/link/project')).resolves.toEqual({
      status: 'valid',
      path: '/real/project',
    })
    expect(callMock).toHaveBeenCalledTimes(1)
  })

  it('recovers a deleted saved directory to the live Harness default', async () => {
    callMock
      .mockRejectedValueOnce({ code: 'S211', message: 'not found' })
      .mockResolvedValueOnce({ default_root: '/work/stack' })
      .mockResolvedValueOnce({ path: '/work/stack-canonical' })

    await expect(activateWorkingDir('/private/tmp/deleted')).resolves.toEqual({
      status: 'recovered',
      path: '/work/stack-canonical',
    })
  })

  it('clears the current scope when neither saved nor default path is usable', async () => {
    callMock
      .mockRejectedValueOnce({ code: 'S211', message: 'not found' })
      .mockResolvedValueOnce({ default_root: null })

    await expect(activateWorkingDir('/private/tmp/deleted')).resolves.toEqual({
      status: 'recovered',
      path: null,
    })
    await expect(fetchDefaultWorkingDir()).resolves.toBeNull()
    expect(callMock).toHaveBeenCalledTimes(2)
  })

  it('keeps the saved scope during a transient worker failure', async () => {
    callMock.mockRejectedValueOnce({ message: 'worker disconnected' })

    await expect(activateWorkingDir('/work/project')).resolves.toEqual({
      status: 'unavailable',
      path: '/work/project',
    })
    expect(callMock).toHaveBeenCalledTimes(1)
  })

  it('does not mistake a missing validation function for a missing directory', async () => {
    callMock.mockRejectedValueOnce({ message: 'function not found' })

    await expect(activateWorkingDir('/work/project')).resolves.toEqual({
      status: 'unavailable',
      path: '/work/project',
    })
    expect(callMock).toHaveBeenCalledTimes(1)
  })

  it('keeps the saved scope when default resolution is temporarily unavailable', async () => {
    callMock
      .mockRejectedValueOnce({ code: 'S211', message: 'not found' })
      .mockRejectedValueOnce({ message: 'harness disconnected' })

    // The folder is confirmed gone even though no fallback resolved, unlike
    // a validation outage (no `missing`).
    await expect(activateWorkingDir('/private/tmp/deleted')).resolves.toEqual({
      status: 'unavailable',
      path: '/private/tmp/deleted',
      missing: true,
    })
  })

  it('does not reuse a stale cached default during recovery', async () => {
    callMock
      .mockResolvedValueOnce({ default_root: '/old/default' })
      .mockResolvedValueOnce({ path: '/old/default' })
    await expect(fetchDefaultWorkingDir()).resolves.toBe('/old/default')

    callMock
      .mockRejectedValueOnce({
        code: 'S211',
        message: 'saved path was deleted',
      })
      .mockResolvedValueOnce({ default_root: '/new/default' })
      .mockResolvedValueOnce({ path: '/new/default' })

    await expect(activateWorkingDir('/old/default')).resolves.toEqual({
      status: 'recovered',
      path: '/new/default',
    })
    await expect(fetchDefaultWorkingDir()).resolves.toBe('/new/default')
    expect(callMock).toHaveBeenCalledTimes(5)
  })
})

describe('workingDirRecoveryNotice', () => {
  it('records fallback and unscoped recovery without presenting an error', () => {
    expect(
      workingDirRecoveryNotice('/private/tmp/deleted', '/work/current'),
    ).toBe(
      'working directory changed to /work/current because /private/tmp/deleted is no longer available — applies to the messages that follow',
    )
    expect(workingDirRecoveryNotice('/private/tmp/deleted', null)).toBe(
      'working directory /private/tmp/deleted is no longer available; this session is now unscoped — applies to the messages that follow',
    )
  })
})
