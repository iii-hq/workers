// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it } from 'vitest'
import { usePreferredEditor } from './preferred-editor'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const KEY = 'iii-preferred-editor'

const mounted: Array<() => void> = []
afterEach(() => {
  for (const unmount of mounted.splice(0)) unmount()
  try {
    localStorage.clear()
  } catch {
    // jsdom storage is always there; guard anyway.
  }
})

function renderHook<T>(use: () => T) {
  const container = document.createElement('div')
  const root = createRoot(container)
  let latest: T | undefined
  function Probe() {
    latest = use()
    return null
  }
  act(() => root.render(<Probe />))
  mounted.push(() => act(() => root.unmount()))
  return {
    get current() {
      return latest as T
    },
  }
}

describe('usePreferredEditor across tabs', () => {
  it('follows another tab that saved a different editor', () => {
    const hook = renderHook(() => usePreferredEditor())
    expect(hook.current).toBe('vscode')
    act(() => {
      localStorage.setItem(KEY, 'zed')
      window.dispatchEvent(
        new StorageEvent('storage', { key: KEY, newValue: 'zed' }),
      )
    })
    expect(hook.current).toBe('zed')
  })

  it('notices another tab clearing the whole storage (storage event, key null)', () => {
    localStorage.setItem(KEY, 'zed')
    const hook = renderHook(() => usePreferredEditor())
    expect(hook.current).toBe('zed')
    act(() => {
      localStorage.clear()
      // A tab that calls localStorage.clear() elsewhere fires a storage event
      // whose key is null. Without handling that, this tab would keep showing
      // the stale editor; it must fall back to the default.
      window.dispatchEvent(new StorageEvent('storage', { key: null }))
    })
    expect(hook.current).toBe('vscode')
  })
})
