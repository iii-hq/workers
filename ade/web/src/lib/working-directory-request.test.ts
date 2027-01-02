import { describe, expect, it, vi } from 'vitest'

import {
  onWorkingDirectoryChangeRequest,
  requestFolderOnOpen,
  requestWorkingDirectoryChange,
} from './working-directory-request'

describe('working-directory requests', () => {
  it('routes a normalized request to the first matching session', () => {
    const ignored = vi.fn(() => false)
    const accepted = vi.fn(() => true)
    const duplicate = vi.fn(() => true)
    const disposeIgnored = onWorkingDirectoryChangeRequest(ignored)
    const disposeAccepted = onWorkingDirectoryChangeRequest(accepted)
    const disposeDuplicate = onWorkingDirectoryChangeRequest(duplicate)

    expect(
      requestWorkingDirectoryChange({
        sessionId: ' session-1 ',
        path: ' /private/tmp/project ',
      }),
    ).toBe(true)
    expect(accepted).toHaveBeenCalledWith({
      sessionId: 'session-1',
      path: '/private/tmp/project',
    })
    expect(duplicate).not.toHaveBeenCalled()

    disposeIgnored()
    disposeAccepted()
    disposeDuplicate()
  })

  it('rejects incomplete requests and removes listeners', () => {
    const listener = vi.fn(() => true)
    const dispose = onWorkingDirectoryChangeRequest(listener)

    expect(
      requestWorkingDirectoryChange({ sessionId: '', path: '/tmp/project' }),
    ).toBe(false)
    dispose()
    expect(
      requestWorkingDirectoryChange({
        sessionId: 'session-1',
        path: '/tmp/project',
      }),
    ).toBe(false)
    expect(listener).not.toHaveBeenCalled()
  })
})

it('hands only the last choice to the matching view, once', () => {
  const first = vi.fn()
  const second = vi.fn()
  const request = { sessionId: 'a', path: '/one', from: '/old' }
  requestFolderOnOpen(request, first)
  requestFolderOnOpen({ ...request, path: '/two' }, second)
  const skip = onWorkingDirectoryChangeRequest(() => false)
  const view = vi.fn(() => true)
  const stop = onWorkingDirectoryChangeRequest(view)
  const duplicate = onWorkingDirectoryChangeRequest(view)
  expect(first).not.toHaveBeenCalled()
  expect(second).toHaveBeenCalledExactlyOnceWith(true)
  expect(view).toHaveBeenCalledExactlyOnceWith({ ...request, path: '/two' })
  skip()
  stop()
  duplicate()
})

it('keeps waiting when a page asks and nobody takes that', () => {
  const result = vi.fn()
  requestFolderOnOpen({ sessionId: 'a', path: '/one' }, result)
  expect(requestWorkingDirectoryChange({ sessionId: 'a', path: '/page' })).toBe(
    false,
  )
  const view = vi.fn(() => true)
  onWorkingDirectoryChangeRequest(view)()
  expect(view).toHaveBeenCalledExactlyOnceWith({ sessionId: 'a', path: '/one' })
  expect(result).toHaveBeenCalledExactlyOnceWith(true)
})

it('cancels a pending choice on Undo and expires one nobody takes', () => {
  vi.useFakeTimers()
  try {
    const result = vi.fn()
    const request = { sessionId: 'a', path: '/one' }
    const cancel = requestFolderOnOpen(request, result)
    cancel()
    requestFolderOnOpen(request, result)
    vi.advanceTimersByTime(4_999)
    expect(result).not.toHaveBeenCalled()
    vi.advanceTimersByTime(1)
    expect(result).toHaveBeenCalledExactlyOnceWith(false)
    const late = vi.fn(() => true)
    onWorkingDirectoryChangeRequest(late)()
    expect(late).not.toHaveBeenCalled()
  } finally {
    vi.useRealTimers()
  }
})
