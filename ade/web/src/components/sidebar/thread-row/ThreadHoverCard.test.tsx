// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { SidebarDraftRow } from './SidebarDraftRow'
import { SidebarThreadRow } from './SidebarThreadRow'
import { base, iso, MIN, NOW, runtime, sample } from './thread-row-samples'
import type { SidebarThreadRowProps } from './types'

let root: Root
let host: HTMLElement
const draw = (props: Partial<SidebarThreadRowProps> = {}) =>
  act(() => root.render(<SidebarThreadRow {...base} {...props} />))
const row = () => host.querySelector('[data-row-variant]') as HTMLElement

beforeEach(() => {
  vi.useFakeTimers({ now: NOW })
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

describe('the hover card', () => {
  const card = () => document.querySelector('[data-thread-hover-card]')
  const settle = () =>
    act(async () => void (await vi.runOnlyPendingTimersAsync()))
  const open = async (target: Element) => {
    await act(async () => (target as HTMLElement).focus())
    await settle()
  }

  it('opens for the row, with its pull requests at the foot', async () => {
    draw({ pullRequestList: <ul>#482 Fix the parser</ul> })
    await open(row())
    expect(card()?.textContent).toContain('Port the parser')
    expect(card()?.textContent).toContain('#482 Fix the parser')
  })

  it('stays away when one of the row’s own controls has the focus', async () => {
    draw({
      isPinned: true,
      onUnpin: vi.fn(),
      controls: <button type="button">more</button>,
      pullRequestBadge: <a href="https://example.com/12">12</a>,
    })
    for (const control of host.querySelectorAll('button, a')) {
      await open(control)
      expect(card()).toBeNull()
    }
  })

  const point = (type: string, target: Element, from: Element | null = null) =>
    act(async () => {
      target.dispatchEvent(
        new MouseEvent(type, {
          bubbles: !type.endsWith('enter') && !type.endsWith('leave'),
          relatedTarget: from,
        }),
      )
    })
  const rest = () =>
    act(async () => void (await vi.advanceTimersByTimeAsync(700)))

  it('opens again after the pointer left the row from a control', async () => {
    draw({ isPinned: true, onUnpin: vi.fn() })
    const pin = host.querySelector('button') as HTMLElement
    const enter = async () => {
      await point('mouseenter', row())
      await point('mousemove', row())
      await rest()
    }
    await enter()
    expect(card()).not.toBeNull()
    await point('pointerover', pin, row())
    await point('mouseenter', pin, row())
    await point('mouseleave', pin)
    await point('mouseleave', row())
    await rest()
    expect(card()).toBeNull()
    await enter()
    expect(card()).not.toBeNull()
  })

  it('gives a failure’s reason room for a few lines', async () => {
    draw({
      thread: sample({ runtime: { ...runtime('failed'), lastError: 'no' } }),
      statusDetail: 'Failed: the model is not available in this region',
    })
    await open(row())
    const reason = [...(card()?.querySelectorAll('div') ?? [])].find((el) =>
      el.className.includes('line-clamp-4 break-words'),
    )
    expect(card()?.textContent).toContain('in this region')
    expect(reason).toBeDefined()
  })

  it('says when a used-up limit resets, and then that it has', async () => {
    const limited = (at: number) =>
      sample({
        runtime: {
          ...runtime('failed'),
          lastErrorClass: 'usage_limit',
          limitResetsAt: iso(at),
        },
      })
    draw({ thread: limited(NOW + 90 * MIN) })
    await open(row())
    expect(card()?.textContent).toMatch(/Resets .*\d+:\d\d/)
    draw({ thread: limited(NOW - MIN) })
    expect(card()?.textContent).toContain('The limit has reset')
  })

  it('names the group when the row supplies it', async () => {
    draw({ groupName: 'Trip to Rome' })
    await open(row())
    expect(card()?.textContent).toContain('Trip to Rome')
  })

  it('has none as a preview', async () => {
    draw({ preview: true })
    await open(row())
    expect(card()).toBeNull()
  })
})

describe('unsent words', () => {
  it('stand in the tooltip of the pen', async () => {
    draw({ unsentDraft: 'and then rename it' })
    const pen = host.querySelector('[aria-label="Unsent draft"]') as HTMLElement
    expect(pen.title).toBe('')
    await act(async () => {
      for (const type of ['mouseenter', 'mousemove'])
        pen.dispatchEvent(
          new MouseEvent(type, { bubbles: type === 'mousemove' }),
        )
      await vi.advanceTimersByTimeAsync(700)
    })
    expect(document.body.textContent).toContain('Not sent: and then rename it')
  })

  it('stand on a draft’s own row, which says the folder it starts in', () => {
    act(() =>
      root.render(
        <SidebarDraftRow
          draftId="d"
          preview="Port it"
          project={{ name: 'acme-web', color: 'teal', path: '/Users/u/acme' }}
          isActive={false}
          height={82}
          onNavigate={() => {}}
          onDiscard={() => {}}
        />,
      ),
    )
    expect(host.textContent).toContain('Port it')
    expect(row().getAttribute('aria-description')).toBe('Not sent · ~/acme')
  })
})
