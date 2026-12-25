// @vitest-environment jsdom

import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { act, Profiler } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

/**
 * The conversations context as the real provider hands it out: a NEW object
 * on every store change (a streamed token included), with the active id in
 * it. Driven from the test.
 */
const ctx = vi.hoisted(() => {
  let value: { activeId: string | null; tick: number } = {
    activeId: 'console-a',
    tick: 0,
  }
  const listeners = new Set<() => void>()
  return {
    get: () => value,
    set(next: Partial<{ activeId: string | null }>) {
      value = { ...value, ...next, tick: value.tick + 1 }
      for (const listener of [...listeners]) listener()
    },
    subscribe(listener: () => void) {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
  }
})

vi.mock('@/lib/conversations-context', async () => {
  const { useSyncExternalStore } = await import('react')
  return {
    useConversationsCtxOptional: () =>
      useSyncExternalStore(ctx.subscribe, ctx.get),
  }
})

import { registerExtOverlay } from '@/lib/ui-slots'
import { ExtOverlays } from './ExtOverlays'

let root: Root | null = null
let off: (() => void) | null = null
const seen: (string | null | undefined)[] = []
let overlayCommits = 0

function Counter({ conversationId }: { conversationId?: string | null }) {
  seen.push(conversationId)
  return null
}

beforeEach(() => {
  seen.length = 0
  overlayCommits = 0
  off = registerExtOverlay({
    id: 'test-counter',
    scope: 'test',
    path: 'test/page.js',
    render: (props) => (
      <Profiler id="overlay" onRender={() => overlayCommits++}>
        <Counter {...props} />
      </Profiler>
    ),
  })
  root = createRoot(document.createElement('div'))
  act(() => root?.render(<ExtOverlays />))
})

afterEach(() => {
  act(() => root?.unmount())
  off?.()
  root = null
})

describe('ExtOverlays', () => {
  it('does not re-render an overlay when the chat streams', () => {
    expect(seen).toEqual(['console-a'])
    // Streaming: the context changes many times, the active chat does not.
    for (let i = 0; i < 20; i++) act(() => ctx.set({}))
    expect(seen).toEqual(['console-a'])
    expect(overlayCommits).toBe(1)
  })

  it('re-renders an overlay with the new chat when the active chat changes', () => {
    act(() => ctx.set({ activeId: 'console-b' }))
    expect(seen).toEqual(['console-a', 'console-b'])
    act(() => ctx.set({ activeId: null }))
    expect(seen.at(-1)).toBeNull()
  })

  it('tells overlays where the shell chrome ends, phone and desktop', () => {
    // A worker overlay docked at a fixed 72px covered the pane header's
    // split and close controls (QA 2026-11-16). The layer publishes the
    // chrome's bottom edge: a 56px bar + 56px header on phones, 48 + 44
    // from 640px, each with its 1px hairline.
    const css = readFileSync(
      join(dirname(fileURLToPath(import.meta.url)), '../index.css'),
      'utf8',
    )
    const phone = css.match(
      /\[data-ext-overlays\] \{\s*--overlay-inset-top:\s*(\d+)px;/,
    )
    const desktop = css.match(
      /@media \(min-width: 640px\) \{\s*\[data-ext-overlays\] \{\s*--overlay-inset-top:\s*(\d+)px;/,
    )
    expect(Number(phone?.[1])).toBe(56 + 56 + 1)
    expect(Number(desktop?.[1])).toBe(48 + 44 + 1)
  })

  it('makes room for a line above the pane on a phone, so it covers nothing', () => {
    const here = dirname(fileURLToPath(import.meta.url))
    const css = readFileSync(join(here, '../index.css'), 'utf8')
    // Under the 56px bar, and under the row of workspaces where there is one.
    expect(css).toMatch(/--overlay-strip-top: calc\(56px \+ env\(safe-area/)
    expect(css).toMatch(
      /:has\(> \[data-ext-overlays\] \[data-overlay-strip\]\) > \[data-workspace-panes\] \{\s*margin-top: var\(--spacing-control-touch\);/,
    )
    const app = readFileSync(join(here, '../App.tsx'), 'utf8')
    expect(app).toContain('data-workspace-panes>')
  })
})
