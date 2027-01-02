// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { PermissionModeUnknown } from './PermissionModeUnknown'

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('says that nobody knows only once that lasts', () => {
  const host = document.createElement('div')
  const root = createRoot(host)
  act(() => root.render(<PermissionModeUnknown />))
  act(() => void vi.advanceTimersByTime(29_000))
  expect(host.textContent).toBe('')
  act(() => void vi.advanceTimersByTime(1_000))
  expect(host.textContent).toContain('can’t tell right now')
  act(() => root.unmount())
})
