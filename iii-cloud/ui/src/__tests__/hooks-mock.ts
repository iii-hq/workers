// The `@iii-dev/console-ui/hooks` stand-in: `ui.narrow` drives the pane width; pane state lives in memory,
// and `ui.panes` holds what a pane had stored before it mounted (a reload).
import { useState } from 'react'
import { vi } from 'vitest'

export const ui = { narrow: false, panes: {} as Record<string, unknown> }
export const useContainerNarrow = () => ({ ref: () => undefined, narrow: ui.narrow })
export const useDateTimeFormat = () => undefined
/** A test sets `copyFlash.state = 'failed'` to see the failure. */
export const copyFlash = { state: 'idle' as 'idle' | 'copied' | 'failed', copied: [] as string[] }
export const useCopyFlash = (text = '') => ({
  state: copyFlash.state,
  copy: vi.fn(() => void copyFlash.copied.push(text)),
})
export const usePaneState = <T>(key: string, initial: T) =>
  useState<T>(key in ui.panes ? (ui.panes[key] as T) : initial)
