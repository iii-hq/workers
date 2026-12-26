// @vitest-environment jsdom
import {
  formatDateTime,
  publishDateTimeFormat,
} from '@iii-dev/console-ui/format'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ByAgentPill } from '@/components/chat/ByAgentPill'
import { SystemNotice } from '@/components/chat/SystemNotice'
import { rememberProviderList } from '@/lib/models-catalog'
import { formatReplyClock } from '@/lib/turn-summary'
import { LiveText } from './use-live-text'

const START = new Date(2026, 9, 26, 23, 0).getTime()
const HOUR = 3_600_000
let host: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({ now: START })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  publishDateTimeFormat(null)
  rememberProviderList([])
  vi.useRealTimers()
  vi.unstubAllGlobals()
})
const show = (node: ReactNode) => act(() => root.render(node))

function ReplyTime({ at }: { at: number }) {
  return (
    <p>
      <LiveText read={() => formatReplyClock(at)} />
    </p>
  )
}

function Day({ at }: { at: number }) {
  return (
    <p>
      <LiveText read={() => formatDateTime(at, { time: false })} />
    </p>
  )
}

// jsdom tests run what the React Compiler made of these components.
describe('text that changes without its component being told', () => {
  it('an age moves on by itself', () => {
    show(<ByAgentPill atMs={START} />)
    expect(host.textContent).toBe('by agent · now')
    act(() => vi.advanceTimersByTime(2 * HOUR))
    expect(host.textContent).toBe('by agent · 2h')
  })

  it("yesterday's reply gets its date after midnight", () => {
    show(<ReplyTime at={START} />)
    expect(host.textContent).toBe('11:00 PM')
    act(() => vi.advanceTimersByTime(2 * HOUR))
    expect(host.textContent).toBe('Oct 26, 11:00 PM')
  })

  it('a date follows the format setting', () => {
    show(<Day at={START} />)
    act(() => publishDateTimeFormat({ date: 'ymd' }))
    expect(host.textContent).toBe('2026-10-26')
    act(() => publishDateTimeFormat({ date: 'dmy-dot' }))
    expect(host.textContent).toBe('26.10.2026')
  })

  it('stops its clock with the last text on screen', () => {
    show(<ByAgentPill atMs={START} />)
    expect(vi.getTimerCount()).toBeGreaterThan(0)
    show(null)
    expect(vi.getTimerCount()).toBe(0)
  })

  it('a failed turn shows a provider hint that arrives after it', () => {
    show(
      <SystemNotice
        message={{
          id: 'e_1_error',
          role: 'system',
          kind: 'turn-failure',
          tone: 'error',
          content: 'context/overflow: the context is full',
          technicalDetails: {
            code: 'harness.context_overflow',
            class: 'llm.context_overflow',
            provider: 'llamacpp',
          },
          createdAt: 0,
        }}
      />,
    )
    expect(host.textContent).not.toContain('Raise --ctx-size')
    act(() =>
      rememberProviderList([
        {
          id: 'llamacpp',
          display_name: 'llama.cpp',
          supports_model_listing: true,
          available: true,
          context_overflow_hint: 'Raise --ctx-size on the server.',
        },
      ]),
    )
    expect(host.textContent).toContain('Raise --ctx-size on the server.')
  })
})
