// @vitest-environment jsdom
import { act, Profiler } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { resolveSidebarRowLayout } from '@/lib/sidebar-row-layout'
import { SidebarThreadRow } from './SidebarThreadRow'
import { sidebarRowContent } from './sidebarRowContent'
import { cardLayout, resolveSidebarRowShape } from './sidebarRowLines'
import { base, iso, MIN, NOW, runtime, sample } from './thread-row-samples'
import type { SidebarThreadSummary } from './threadStatus'
import type { SidebarThreadRowProps } from './types'

let root: Root
let host: HTMLElement
const draw = (props: Partial<SidebarThreadRowProps> = {}) =>
  act(() => root.render(<SidebarThreadRow {...base} {...props} />))
const row = () => host.querySelector('[data-row-variant]') as HTMLElement
const line = (name: string) =>
  host.querySelector(`[data-row-line="${name}"]`)?.textContent ?? null
/** The harness marks on a line, in the order they are drawn. */
const marks = (name: string) =>
  [...host.querySelectorAll(`[data-row-line="${name}"] [data-logo]`)].map(
    (mark) => mark.getAttribute('data-logo'),
  )
/** The usual layout without these. */
const hide = (...ids: string[]) => resolveSidebarRowLayout({ hidden: ids })
const pass = (ms: number) => act(() => vi.advanceTimersByTime(ms))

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

describe('what stands on a card', () => {
  it('has the project and the time above the title, the harness beside it', () => {
    draw()
    expect(line('top')).toBe('acme-web5m')
    expect(line('middle')).toBe('Port the parser')
    expect(marks('middle')).toEqual(['openai'])
    // Nothing but the harness for the bottom line: it folds.
    expect(line('bottom')).toBeNull()
  })

  it('opens the bottom line for what a chat is linked to', () => {
    draw({ pullRequestBadge: <b>+53</b>, issueBadge: <b>2256</b> })
    expect(line('bottom')).toBe('+532256')
  })

  it('follows the layout it is given', () => {
    const layout = resolveSidebarRowLayout({
      top: ['title', 'time'],
      middle: [],
      bottom: ['projectIcon', 'projectName', 'spacer', 'agents'],
      hidden: [],
    })
    draw({ layout })
    expect(line('top')).toBe('Port the parser5m')
    expect(line('middle')).toBeNull()
    expect(line('bottom')).toBe('acme-web')
  })

  it('keeps a status in the corner when the time is hidden', () => {
    const layout = hide('time')
    draw({ layout })
    expect(line('top')).toBe('acme-web')
    draw({ layout, thread: sample({ runtime: runtime('failed') }) })
    expect(line('top')).toBe('acme-webFailed')
  })

  it('keeps a status there wherever the time is, outside what is cut', () => {
    const asks = sample({ hasPendingApprovals: true })
    const everything = ['pullRequest', 'title', 'agents', 'subagents', 'time']
    const layouts: Record<string, string[]>[] = [
      { top: ['projectName', 'time', 'spacer', 'issues'] },
      { middle: ['title', 'time'] },
      { middle: [...everything, ...Array(20).fill('spacer')], top: [] },
      { bottom: ['time'] },
    ]
    for (const lines of layouts) {
      const layout = resolveSidebarRowLayout(lines)
      draw({ layout, thread: asks, pullRequestBadge: <b>+53</b> })
      const status = host.querySelector('[data-status="approval"]')
      expect(status?.closest('[data-row-time]')).not.toBeNull()
      expect(status?.closest('.overflow-x-clip')).toBeNull()
      expect(host.querySelectorAll('[data-status]')).toHaveLength(1)
      // Said instead of the age, not beside it.
      expect(row().textContent).not.toContain('5m')
      expect(host.querySelector('[data-row-title]')).not.toBeNull()
    }
  })

  // How wide that leaves the title only a browser says.
  it('cuts what stands before the title as one, never the title for it', () => {
    const title = () => host.querySelector('[data-row-title]')
    const badge = <b data-testid="badge">+53</b>
    const drawn = (...middle: string[]) =>
      draw({
        layout: resolveSidebarRowLayout({ middle }),
        thread: sample({ hasPendingApprovals: true }),
        pullRequestBadge: badge,
      })
    const box = () =>
      host.querySelector('[data-testid="badge"]')?.closest('.overflow-x-clip')
    drawn('pullRequest', 'spacer', 'title')
    expect(box()?.contains(title())).toBe(false)
    expect(box()?.parentElement).toBe(title()?.parentElement)
    expect(box()?.getAttribute('style')).toBe('--spacers: 1;')
    drawn('title', 'pullRequest')
    expect(box()?.contains(title())).toBe(true)
    // The time says nothing beside a status, and leaves no gap either.
    drawn('time', 'title')
    expect(title()?.previousElementSibling).toBeNull()
  })

  it('leaves a compact row’s title less, or its caret would be cut', () => {
    draw({ variant: 'folder' })
    const title = host.querySelector('[data-row-title]')
    expect(title?.classList.contains('min-w-12')).toBe(true)
    expect(title?.classList.contains('min-w-1/2')).toBe(false)
  })

  it('stacks the last three harnesses, the current one in front', () => {
    draw({
      thread: sample({
        providerInstanceHistory: ['opencode', 'acp-claude', 'cursor', 'codex'],
      }),
    })
    expect(
      [...host.querySelectorAll('[data-earlier-harness]')].map((el) =>
        el.getAttribute('data-earlier-harness'),
      ),
    ).toEqual(['acp-claude', 'cursor'])
  })
})

describe('a status and a title', () => {
  const loose = {
    project: null,
    providerEntryByInstanceId: new Map(),
    modelLabel: 'Opus 5.6',
  }
  const failed = sample({ runtime: runtime('failed') })
  const own = (props: Parameters<typeof draw>[0] = {}) => {
    const all = { ...base, ...loose, ...props }
    return cardLayout(all.layout, sidebarRowContent(all))
  }

  it('never share a line of a card, whatever it has to name', () => {
    for (const props of [{}, loose, { underProject: true }]) {
      draw({ ...props, layout: own(props), thread: failed })
      expect(line('top')).toContain('Failed')
      expect(line('middle')).toBe('Port the parser')
    }
  })

  it('has the model’s name where there is neither project nor harness', () => {
    draw({ ...loose, layout: own(), isPinned: true })
    expect(line('top')).toBe('Opus 5.65m')
    // The pin follows it, as it does a project's mark.
    const top = host.querySelector('[data-row-line="top"]')?.innerHTML ?? ''
    expect(top.indexOf('data-model-name')).toBeLessThan(top.indexOf('Pinned'))
  })

  it('has a name there for a chat without a model too', () => {
    const none = { modelLabel: null }
    draw({ ...loose, ...none, layout: own(none) })
    expect(line('top')).toBe('iii5m')
  })

  it('has a sign of its own for a used-up limit', () => {
    const icon = (error: 'usage_limit' | null) => {
      const failure = { ...runtime('failed'), lastErrorClass: error }
      draw({ variant: 'folder', thread: sample({ runtime: failure }) })
      return host.querySelector('[data-status] svg')?.innerHTML
    }
    expect(icon('usage_limit')).not.toBe(icon(null))
  })

  it('tells a question from an approval by its colour too', () => {
    const colour = (thread: Partial<SidebarThreadSummary>) => {
      draw({ thread: sample(thread) })
      return host
        .querySelector('[data-status]')
        ?.className.match(/text-(?:person|warn-strong)/)?.[0]
    }
    expect(colour({ hasPendingUserInput: true })).toBe('text-person')
    expect(colour({ hasPendingApprovals: true })).toBe('text-warn-strong')
  })

  it('says it on one line too, but for a sub-agent’s, which has the sign alone', () => {
    draw({ variant: 'folder', thread: failed })
    expect(host.querySelector('[data-status="failed"]')?.textContent).toBe(
      'Failed',
    )
    expect(host.querySelector('[data-status] .sr-only')).toBeNull()
    draw({ variant: 'folder', signOnly: true, thread: failed })
    const status = host.querySelector('[data-status="failed"]')
    expect(status?.querySelector('.sr-only')?.textContent).toBe('Failed')
    expect(status?.childNodes).toHaveLength(2)
    draw({ thread: failed })
    expect(host.querySelector('[data-status] .sr-only')).toBeNull()
  })
})

describe('a title that may wrap', () => {
  it('has one weight, so opening the chat never needs another line', () => {
    const weight = (props: Partial<SidebarThreadRowProps>) => {
      draw(props)
      return host
        .querySelector('[data-row-title]')
        ?.className.match(/font-(?:normal|medium)/)?.[0]
    }
    expect(weight({ isActive: true })).toBe('font-medium')
    for (const isActive of [false, true]) {
      expect(weight({ layout: wrap(), isActive })).toBe('font-normal')
    }
  })

  const wrap = (keepLines: ('middle' | 'bottom')[] = []) => ({
    ...resolveSidebarRowLayout({
      top: ['projectIcon', 'projectName', 'spacer', 'time'],
      middle: ['title:wrap'],
      bottom: ['spacer', 'agents'],
      hidden: [],
    }),
    keepLines,
  })
  const heightOf = (layout: ReturnType<typeof wrap>) =>
    resolveSidebarRowShape({
      variant: 'card',
      layout,
      content: sidebarRowContent(base),
    })

  it('takes a second line on a card, and stays on one elsewhere', () => {
    draw({ layout: wrap() })
    const title = () => host.querySelector('[data-row-title]')?.className
    expect(title()).toContain('line-clamp-2')
    draw({ layout: wrap(), variant: 'folder' })
    expect(title()).toContain('truncate')
  })

  it('grows only when it needs to, or has its room kept for it', () => {
    expect(heightOf(wrap())).toMatchObject({ titleGrows: true, height: 64 })
    expect(heightOf(wrap(['middle', 'bottom']))).toMatchObject({
      titleGrows: false,
      height: 102,
    })
  })
})

describe('without a pointer that hovers', () => {
  it('has the controls beside the time, and finger-sized lines', () => {
    draw({
      variant: 'folder',
      touch: true,
      controls: <button type="button">more</button>,
    })
    const controls = host.querySelector('[data-row-controls]')?.className
    expect(controls).not.toContain('opacity-0')
    expect(host.querySelector('[data-row-time]')?.className).not.toContain(
      'opacity-0',
    )
    expect(row().className).toContain('h-11')
  })
})

describe('the other variants', () => {
  it('does not name the project under its header', () => {
    const pullRequestBadge = <b>12</b>
    const all = { ...base, underProject: true, pullRequestBadge }
    const layout = cardLayout(all.layout, sidebarRowContent(all))
    draw({ underProject: true, pullRequestBadge, layout })
    expect(host.textContent).not.toContain('acme-web')
    expect(line('top')).toBe('codex5m')
    expect(line('middle')).toBe('Port the parser')
    expect(line('bottom')).toBe('12')
  })

  it('has one line, whatever the layout says', () => {
    draw({
      variant: 'folder',
      pullRequestBadge: <b>12</b>,
      thread: sample({ hasPendingApprovals: true }),
    })
    expect(host.textContent).toBe('Port the parserApproval')
    expect(host.querySelector('[data-row-line="bottom"]')).toBeNull()
  })
})

describe('a filed row, and what the layout hides', () => {
  it('shows a filed chat’s status when it has one, else its age', () => {
    // Nothing takes a chat out of the archive by itself, so the row has to say it.
    draw({ variant: 'slim', thread: sample({ hasPendingApprovals: true }) })
    expect(host.querySelector('[data-row-time]')?.textContent).toBe('Approval')
    draw({ variant: 'slim' })
    expect(host.querySelector('[data-row-time]')?.textContent).toBe('5m')
  })

  it('keeps what the layout hides off the one-line rows too', () => {
    const issueBadge = <b>2256</b>
    draw({ variant: 'slim', issueBadge })
    expect(host.textContent).toContain('2256')
    expect(host.querySelector('[data-project-color]')).not.toBeNull()
    draw({
      variant: 'slim',
      issueBadge,
      layout: hide('issues', 'projectIcon'),
    })
    expect(host.textContent).not.toContain('2256')
    expect(host.querySelector('[data-project-color]')).toBeNull()
  })
})

describe('the status', () => {
  const says = (thread: Partial<SidebarThreadSummary>) => {
    draw({ thread: sample(thread) })
    return host.querySelector('[data-row-time]')?.textContent
  }

  it('says each state in its word', () => {
    expect(says({ runtime: runtime('running') })).toBe('Working')
    expect(says({ runtime: runtime('idle') })).toBe('Waiting')
    expect(
      says({ runtime: runtime('running'), blockedOnThreadWait: true }),
    ).toBe('Waiting')
    expect(
      says({ runtime: runtime('running'), hasPendingApprovals: true }),
    ).toBe('Approval')
    expect(says({ hasPendingUserInput: true })).toBe('Input')
    const action = { hasPendingUserAction: true }
    expect(says({ ...action, runtime: runtime('running') })).toBe('Needs you')
    expect(says({ ...action, hasPendingUserInput: true })).toBe('Input')
    expect(says({ ...action, hasPendingApprovals: true })).toBe('Approval')
    expect(says({ runtime: runtime('failed') })).toBe('Failed')
    expect(
      says({
        runtime: { ...runtime('failed'), lastErrorClass: 'usage_limit' },
      }),
    ).toBe('Limited')
    expect(
      says({
        latestRun: { status: 'completed', completedAt: iso(NOW - MIN) },
        lastVisitedAt: iso(0),
      }),
    ).toBe('Done')
    expect(says({})).toBe('5m')
  })

  it('ticks without drawing the row again', () => {
    const drawn = vi.fn()
    function Counted() {
      drawn()
      return (
        <SidebarThreadRow
          {...base}
          thread={sample({ runtime: runtime('running', NOW - 58_000) })}
        />
      )
    }
    const commits = vi.fn()
    act(() =>
      root.render(
        <Profiler id="list" onRender={commits}>
          <Counted />
        </Profiler>,
      ),
    )
    const time = () => host.querySelector('[data-row-time]')?.textContent
    expect(time()).toBe('Working58s')
    commits.mockClear()
    pass(1_000)
    pass(1_000)
    expect(time()).toBe('Working1m')
    expect(commits).toHaveBeenCalledTimes(2)
    // Whole minutes from here on: the timer runs, nothing is drawn.
    pass(50_000)
    expect(commits).toHaveBeenCalledTimes(2)
    expect(drawn).toHaveBeenCalledTimes(1)
  })

  it('lets an age move on by itself, with one timer for every row', () => {
    act(() =>
      root.render(
        Array.from({ length: 30 }, (_, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: a fixed list.
          <SidebarThreadRow key={i} {...base} />
        )),
      ),
    )
    expect(vi.getTimerCount()).toBe(1)
    pass(MIN)
    expect(host.querySelector('[data-row-time]')?.textContent).toBe('6m')
    act(() => root.render(null))
    expect(vi.getTimerCount()).toBe(0)
  })
})

describe('what the row does', () => {
  it('opens by click, Enter and space, and renames by double-click and F2', () => {
    const onThreadClick = vi.fn()
    const onStartRename = vi.fn()
    draw({ onThreadClick, onStartRename })
    act(() => row().click())
    for (const key of ['Enter', ' ', 'F2'])
      act(() => {
        row().dispatchEvent(
          new KeyboardEvent('keydown', { key, bubbles: true }),
        )
      })
    act(() => {
      row().dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
    })
    expect(onThreadClick).toHaveBeenCalledTimes(3)
    expect(onStartRename).toHaveBeenCalledTimes(2)
  })

  it('unpins and discards a draft without opening the chat', () => {
    const calls = { open: vi.fn(), unpin: vi.fn(), discard: vi.fn() }
    draw({
      isPinned: true,
      unsentDraft: 'and then',
      onThreadClick: calls.open,
      onUnpin: calls.unpin,
      onDiscardDraft: calls.discard,
    })
    expect(host.querySelector('[aria-label="Unsent draft"]')).not.toBeNull()
    for (const button of host.querySelectorAll('button'))
      act(() => button.click())
    expect(calls.unpin).toHaveBeenCalledTimes(1)
    expect(calls.discard).toHaveBeenCalledTimes(1)
    expect(calls.open).not.toHaveBeenCalled()
  })

  const dropFile = (types: string[], target: Element = row()) => {
    const file = new File(['x'], 'notes.txt')
    const event = new Event('drop', { bubbles: true, cancelable: true })
    Object.assign(event, {
      dataTransfer: {
        types,
        files: [file],
        items: [
          {
            kind: 'file',
            getAsFile: () => file,
            webkitGetAsEntry: () => ({ isDirectory: false }),
          },
          {
            kind: 'file',
            getAsFile: () => new File([], 'folder'),
            webkitGetAsEntry: () => ({ isDirectory: true }),
          },
        ],
      },
    })
    act(() => {
      target.dispatchEvent(event)
    })
    return file
  }

  it('takes dropped files, not folders, and leaves the list’s own drag alone', () => {
    const onFileDropThreads = vi.fn()
    const onDrop = vi.fn()
    draw({ onFileDropThreads, surfaceProps: { onDrop } })
    dropFile(['application/x-list-item'])
    expect(onFileDropThreads).not.toHaveBeenCalled()
    const file = dropFile(['Files'])
    expect(onFileDropThreads.mock.calls).toEqual([[[file]]])
    expect(onDrop).toHaveBeenCalledTimes(2)
  })

  it('takes them in the gap to the next card too', () => {
    const onFileDropThreads = vi.fn()
    draw({ onFileDropThreads })
    const gap = row().parentElement as HTMLElement
    expect(gap.className).toContain('py-0.5')
    expect(onFileDropThreads.mock.calls).toEqual([])
    const file = dropFile(['Files'], gap)
    expect(onFileDropThreads.mock.calls).toEqual([[[file]]])
  })

  it('takes no files as a preview', () => {
    const onFileDropThreads = vi.fn()
    draw({ preview: true, onFileDropThreads })
    dropFile(['Files'])
    expect(onFileDropThreads).not.toHaveBeenCalled()
  })
})
