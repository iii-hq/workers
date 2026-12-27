// @vitest-environment jsdom
import { act } from 'react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

interface Fiber {
  tag: number
  flags: number
  alternate: Fiber | null
  child: Fiber | null
  sibling: Fiber | null
}

/** Function components, `forwardRef` and `memo`, as React numbers them. */
const COMPONENTS = new Set([0, 11, 14, 15])
const PERFORMED_WORK = 1

let redraws = 0
/** Components drawn again in a commit, found as React's DevTools find them. */
function count(fiber: Fiber | null, before: Fiber | null) {
  const old = new Set<Fiber>()
  for (let f = before; f; f = f.sibling) old.add(f)
  for (let f = fiber; f; f = f.sibling) {
    if (old.has(f)) continue
    const was = f.alternate && old.has(f.alternate) ? f.alternate : null
    if (was && COMPONENTS.has(f.tag) && f.flags & PERFORMED_WORK) redraws++
    if (was?.child !== f.child || !was) count(f.child, was?.child ?? null)
  }
}

// React looks for the hook when it loads, so it has to be there first.
vi.hoisted(() => {
  Object.assign(globalThis, {
    __REACT_DEVTOOLS_GLOBAL_HOOK__: {
      supportsFiber: true,
      inject: () => 1,
      onCommitFiberUnmount() {},
      onPostCommitFiberRoot() {},
      onCommitFiberRoot(_: number, root: { current: Fiber }) {
        const seen = (globalThis as { __onCommit?: (f: Fiber) => void })
          .__onCommit
        seen?.(root.current)
      },
    },
  })
})

import { createRoot, type Root } from 'react-dom/client'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Message } from '@/types/chat'
import { MessageList } from './MessageList'

let host: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('__onCommit', (f: Fiber) =>
    count(f.child, f.alternate?.child ?? null),
  )
  Element.prototype.scrollTo ??= () => {}
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const history = Array.from({ length: 4 }, (_, i): Message[] => [
  { id: `u${i}`, role: 'user', content: 'Question', createdAt: 1 },
  {
    id: `c${i}`,
    role: 'function-call',
    functionId: 'shell::run',
    functionCallId: `f${i}`,
    input: { command: 'ls' },
    output: { ok: true },
    createdAt: 2,
  },
  {
    id: `a${i}`,
    role: 'assistant',
    content: 'An answer with a [link](https://a.example) and `code`.',
    stopReason: 'end',
    createdAt: 5_000,
  },
]).flat()

/**
 * What a word of a reply may cost, in components drawn again. A count, so a
 * slow machine changes nothing. Lower it when a change makes the list cheaper.
 */
const BUDGET = 130

it('a word of a reply stays within its redraw budget', () => {
  const draw = (words: number) =>
    act(() =>
      root.render(
        <TooltipProvider>
          <MessageList
            messages={[
              ...history,
              {
                id: 'live',
                role: 'assistant',
                content: 'word '.repeat(words),
                streaming: true,
                createdAt: 9_000,
              },
            ]}
          />
        </TooltipProvider>,
      ),
    )
  for (let words = 1; words <= 4; words++) draw(words)
  redraws = 0
  for (let words = 5; words <= 24; words++) draw(words)
  expect(redraws / 20).toBeGreaterThan(0)
  expect(redraws / 20).toBeLessThanOrEqual(BUDGET)
})
