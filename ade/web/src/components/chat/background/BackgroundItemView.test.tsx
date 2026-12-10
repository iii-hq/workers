// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  BackgroundItemView,
  type BackgroundItemViewProps,
  itemStatusLine,
} from './BackgroundItemView'
import type {
  BackgroundItem,
  MonitorEvent,
  ShellRead,
} from './background-items'

const T0 = 1_765_357_200_000
const NOW = T0 + 252_000

function item(extra: Partial<BackgroundItem> = {}): BackgroundItem {
  return {
    id: 'b1',
    kind: 'shell',
    n: 1,
    toolCallId: 'toolu_1',
    command: 'npm run dev',
    description: 'Start the dev server',
    state: 'running',
    startedAtMs: T0,
    bytes: 6,
    ...extra,
  }
}

/** A shell whose output file holds `text`; reads slice it like acp-client. */
function shellFile(initial: string) {
  let text = initial
  const reads: Array<number | undefined> = []
  const readShell = vi.fn(async (_id: string, after?: number) => {
    reads.push(after)
    const from = after ?? 0
    return {
      from,
      next: text.length,
      text: text.slice(from),
      more: false,
      truncated: false,
    } satisfies ShellRead
  })
  return {
    readShell,
    reads,
    append(more: string) {
      text += more
      return text.length
    },
  }
}

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // A desktop: the view is a dialog.
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

async function render(props: Partial<BackgroundItemViewProps>) {
  const full: BackgroundItemViewProps = {
    item: item(),
    now: NOW,
    events: [],
    onStop: vi.fn(),
    onClose: vi.fn(),
    readShell: vi.fn(),
    ...props,
  }
  await act(async () => {
    root.render(<BackgroundItemView {...full} />)
  })
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
  return full
}

const output = () =>
  document.body.querySelector('[data-background-output]')?.textContent ?? ''

describe('itemStatusLine', () => {
  it('says what it is, how it runs and for how long', () => {
    expect(itemStatusLine(item(), NOW)).toBe('shell 1 · Running · 4:12')
    expect(itemStatusLine(item({ state: 'stopping' }), NOW)).toBe(
      'shell 1 · Stopping… · 4:12',
    )
    expect(itemStatusLine(item({ kind: 'monitor', eventCount: 7 }), NOW)).toBe(
      'monitor 1 · live · 7 events · 4:12',
    )
    expect(
      itemStatusLine(
        item({ state: 'exited', exitCode: 1, endedAtMs: T0 + 60_000 }),
        NOW,
      ),
    ).toBe('shell 1 · Exited 1 · 1 min')
  })
})

describe("a shell's output", () => {
  it('reads the last of it, then reads on from next as bytes grow', async () => {
    const file = shellFile('ready\n')
    const props = await render({ readShell: file.readShell })
    expect(output()).toBe('ready\n')
    expect(file.reads).toEqual([undefined])
    const bytes = file.append('GET / 200\n')
    await render({ ...props, item: item({ bytes }) })
    expect(output()).toBe('ready\nGET / 200\n')
    expect(file.reads).toEqual([undefined, 6])
  })

  it('reads a burst that grew while a read was out', async () => {
    const file = shellFile('a\n')
    const props = await render({
      readShell: file.readShell,
      item: item({ bytes: 2 }),
    })
    // Bytes the item already counts but the next read will find more.
    file.append('b\n')
    const bytes = file.append('c\n')
    await render({ ...props, item: item({ bytes: 4 }) })
    await render({ ...props, item: item({ bytes }) })
    expect(output()).toBe('a\nb\nc\n')
  })

  it('says when the start was cut', async () => {
    const readShell = vi.fn(async () => ({
      from: 65_536,
      next: 70_000,
      text: 'tail\n',
      more: false,
      truncated: true,
    }))
    await render({ readShell, item: item({ bytes: 70_000 }) })
    expect(output()).toContain('tail')
    expect(
      document.body.querySelector('[data-background-output]')?.textContent,
    ).toMatch(/earlier/i)
  })

  it('says so when it cannot be read', async () => {
    const readShell = vi.fn(async () => {
      throw { code: 'handler_error', message: 'no such item' }
    })
    await render({ readShell })
    expect(document.body.textContent).toContain('no such item')
  })

  it('Stop asks the agent; a stopping item says "Stopping…"', async () => {
    const file = shellFile('ready\n')
    const props = await render({ readShell: file.readShell })
    await act(() =>
      document.body
        .querySelector<HTMLButtonElement>('[data-background-action="stop"]')
        ?.click(),
    )
    expect(props.onStop).toHaveBeenCalledWith('b1')
    await render({ ...props, item: item({ state: 'stopping' }) })
    expect(
      document.body.querySelector('[data-background-action="stop"]'),
    ).toBeNull()
    expect(
      document.body.querySelector('[data-background-stopping]')?.textContent,
    ).toBe('Stopping…')
  })

  it('Show in transcript lands on the call and closes the view', async () => {
    const onShowInTranscript = vi.fn()
    const file = shellFile('ready\n')
    const props = await render({
      readShell: file.readShell,
      onShowInTranscript,
    })
    await act(() =>
      document.body
        .querySelector<HTMLButtonElement>(
          '[data-background-action="show-in-transcript"]',
        )
        ?.click(),
    )
    expect(onShowInTranscript).toHaveBeenCalledWith('toolu_1')
    expect(props.onClose).toHaveBeenCalled()
  })
})

describe("a monitor's feed", () => {
  const ev = (seq: number, line: string, stderr?: boolean): MonitorEvent => ({
    seq,
    atMs: T0 + seq * 1000,
    line,
    ...(stderr ? { stderr } : {}),
  })
  const monitor = item({
    id: 'm1',
    kind: 'monitor',
    command: 'kubectl logs -f deploy/api',
    description: 'Watch the deploy logs',
    eventCount: 3,
  })

  it('lists every event, stderr marked, and filters them', async () => {
    await render({
      item: monitor,
      events: [
        ev(1, 'rollout 1/3 healthy'),
        ev(2, 'readiness probe failed', true),
        ev(3, 'rollout 2/3 healthy'),
      ],
    })
    const rows = () =>
      [...document.body.querySelectorAll('[data-background-feed] li')].map(
        (row) => row.lastElementChild?.textContent,
      )
    expect(rows()).toEqual([
      'rollout 1/3 healthy',
      'readiness probe failed',
      'rollout 2/3 healthy',
    ])
    expect(
      document.body
        .querySelector('[data-event-seq="2"]')
        ?.getAttribute('data-stderr'),
    ).toBe('true')
    const filter = document.body.querySelector<HTMLInputElement>(
      'input[aria-label="Filter events"]',
    )
    await act(async () => {
      if (!filter) return
      const set = Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        'value',
      )?.set
      set?.call(filter, 'healthy')
      filter.dispatchEvent(new Event('input', { bubbles: true }))
    })
    expect(rows()).toEqual(['rollout 1/3 healthy', 'rollout 2/3 healthy'])
  })
})
