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
  let gen = 0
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
      outputGen: gen,
    } satisfies ShellRead
  })
  return {
    readShell,
    reads,
    append(more: string) {
      text += more
      return text.length
    },
    /** The file replaced: its output starts over, a generation up. */
    reset(fresh: string) {
      text = fresh
      gen += 1
      return { bytes: text.length, outputGen: gen }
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
      'shell 1 · Stopping · 4:12',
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

describe('the title of an opened item', () => {
  it.each([
    ['dialog', false],
    ['sheet on a phone', true],
  ])('is its whole description, in a %s', async (_where, matches) => {
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches,
      media: query,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
    await render({
      item: item({ description: 'Run with API_KEY=hunter2' }),
      readShell: shellFile('ok\n').readShell,
    })
    expect(document.body.textContent).toContain('Run with API_KEY=hunter2')
  })
})

describe("a shell's output", () => {
  it('stands under the whole command', async () => {
    await render({
      item: item({ command: 'API_KEY=hunter2 make', description: undefined }),
      readShell: shellFile('ok\n').readShell,
    })
    expect(document.body.textContent).toContain('API_KEY=hunter2 make')
  })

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

  it('starts over when the output does (output_gen): drops what it shows and reads from 0', async () => {
    const file = shellFile('old build\nstep 2\n')
    const props = await render({
      readShell: file.readShell,
      item: item({ bytes: 17, outputGen: 0 }),
    })
    expect(output()).toBe('old build\nstep 2\n')
    const fresh = file.reset('new run\n')
    await render({ ...props, item: item(fresh) })
    expect(output()).toBe('new run\n')
    expect(file.reads).toEqual([undefined, 0])
    const bytes = file.append('done\n')
    await render({ ...props, item: item({ bytes, outputGen: 1 }) })
    expect(output()).toBe('new run\ndone\n')
    expect(file.reads).toEqual([undefined, 0, 8])
  })

  it('drops a read of the old output that lands after it started over', async () => {
    let release: (answer: ShellRead) => void = () => {}
    const reads: Array<number | undefined> = []
    const readShell = vi.fn((_id: string, after?: number) => {
      reads.push(after)
      if (after === undefined)
        return Promise.resolve({
          from: 0,
          next: 4,
          text: 'old\n',
          more: false,
          truncated: false,
          outputGen: 0,
        } satisfies ShellRead)
      if (after === 4)
        return new Promise<ShellRead>((resolve) => (release = resolve))
      return Promise.resolve({
        from: 0,
        next: 4,
        text: 'new\n',
        more: false,
        truncated: false,
        outputGen: 1,
      } satisfies ShellRead)
    })
    const props = await render({ readShell, item: item({ bytes: 4 }) })
    // More old output, read from 4 and still out when the file is replaced.
    await render({ ...props, item: item({ bytes: 9 }) })
    await render({ ...props, item: item({ bytes: 4, outputGen: 1 }) })
    await act(async () =>
      release({
        from: 4,
        next: 9,
        text: 'more\n',
        more: false,
        truncated: false,
        outputGen: 0,
      }),
    )
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect(output()).toBe('new\n')
    expect(reads).toEqual([undefined, 4, 0])
  })

  it("shows a progress bar's last frame, as a terminal does", async () => {
    const file = shellFile(
      'npm ci\n\r[==   ] 40%\r[=====] 100%\nadded 812 packages\n',
    )
    await render({ readShell: file.readShell })
    expect(output()).toBe('npm ci\n[=====] 100%\nadded 812 packages\n')
  })

  it('says a nonzero exit in red in its status line', async () => {
    await render({
      item: item({ state: 'exited', exitCode: 1, endedAtMs: T0 + 60_000 }),
    })
    const line = document.body.querySelector(
      '[data-background-status] span.truncate',
    )
    expect(line?.textContent).toBe('shell 1 · Exited 1 · 1 min')
    expect(line?.className).toContain('text-alert')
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

  it('tries a failed first read again, and shows the output once it comes', async () => {
    vi.useFakeTimers()
    try {
      const file = shellFile('ready\n')
      let failing = true
      const readShell = vi.fn(async (id: string, after?: number) => {
        if (failing) throw { code: 'timeout', message: 'no answer' }
        return file.readShell(id, after)
      })
      await act(async () => {
        root.render(
          <BackgroundItemView
            item={item()}
            now={NOW}
            events={[]}
            onStop={vi.fn()}
            onClose={vi.fn()}
            readShell={readShell}
          />,
        )
      })
      await act(() => vi.advanceTimersByTimeAsync(0))
      expect(document.body.textContent).toContain('no answer')
      failing = false
      await act(() => vi.advanceTimersByTimeAsync(1000))
      expect(output()).toBe('ready\n')
      expect(readShell).toHaveBeenCalledTimes(2)
    } finally {
      vi.useRealTimers()
    }
  })

  it('reads the tail when the item ends, even at the same bytes as a read that failed', async () => {
    const file = shellFile('ready\n')
    let failing = false
    const readShell = vi.fn(async (id: string, after?: number) => {
      if (failing) throw { code: 'timeout', message: 'no answer' }
      return file.readShell(id, after)
    })
    const props = await render({ readShell })
    // The output notice's read fails...
    failing = true
    const bytes = file.append('[exited with code 0]\n')
    await render({ ...props, readShell, item: item({ bytes }) })
    expect(output()).toBe('ready\n')
    // ...and the `exited` notice carries the same bytes: the state reads it.
    failing = false
    await render({
      ...props,
      readShell,
      item: item({ bytes, state: 'exited', exitCode: 0 }),
    })
    expect(output()).toBe('ready\n[exited with code 0]\n')
  })

  it('reads on from next at once after a reconnect (epoch), not after its backoff', async () => {
    const file = shellFile('ready\n')
    let failing = false
    const readShell = vi.fn(async (id: string, after?: number) => {
      if (failing) throw { code: 'disconnected', message: 'no engine' }
      return file.readShell(id, after)
    })
    const props = await render({ readShell, epoch: 0 })
    // Output while the tab is away: its read fails, the retry waits 1 s.
    failing = true
    const bytes = file.append('GET / 200\n')
    await render({ ...props, readShell, item: item({ bytes }), epoch: 0 })
    expect(output()).toBe('ready\n')
    // Back: the same bytes, a new epoch, and the read goes now.
    failing = false
    await render({ ...props, readShell, item: item({ bytes }), epoch: 1 })
    expect(output()).toBe('ready\nGET / 200\n')
  })

  it('Stop asks the agent; while it stops, the same button says "Stopping", busy, and asks nothing', async () => {
    const file = shellFile('ready\n')
    const props = await render({ readShell: file.readShell })
    const stop = document.body.querySelector<HTMLButtonElement>(
      '[data-background-action="stop"]',
    )
    await act(() => stop?.click())
    expect(props.onStop).toHaveBeenCalledWith('b1')
    stop?.focus()
    await render({ ...props, item: item({ state: 'stopping' }) })
    const busy = document.body.querySelector<HTMLButtonElement>(
      '[data-background-action="stop"]',
    )
    expect(busy).toBe(stop)
    expect(document.activeElement).toBe(stop)
    expect(busy?.textContent).toBe('Stopping')
    expect(busy?.getAttribute('aria-busy')).toBe('true')
    await act(() => busy?.click())
    expect(props.onStop).toHaveBeenCalledTimes(1)
  })

  it('Show in transcript closes the view once the transcript landed on the call', async () => {
    const onShowInTranscript = vi.fn(async () => 'shown' as const)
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
    expect(onShowInTranscript).toHaveBeenCalledWith(props.item)
    expect(props.onClose).toHaveBeenCalled()
  })

  it("Show in transcript keeps the view open, saying so, when the call can't be found", async () => {
    let answer: (found: 'missing') => void = () => {}
    const onShowInTranscript = vi.fn(
      () => new Promise<'missing'>((resolve) => (answer = resolve)),
    )
    const file = shellFile('ready\n')
    const props = await render({
      readShell: file.readShell,
      onShowInTranscript,
    })
    const button = () =>
      document.body.querySelector<HTMLButtonElement>(
        '[data-background-action="show-in-transcript"]',
      )
    await act(() => button()?.click())
    expect(button()?.textContent).toBe('Finding its call')
    expect(button()?.getAttribute('aria-busy')).toBe('true')
    await act(() => button()?.click())
    expect(onShowInTranscript).toHaveBeenCalledTimes(1)
    await act(async () => answer('missing'))
    expect(props.onClose).not.toHaveBeenCalled()
    expect(
      document.body.querySelector('[data-background-call-missing]')
        ?.textContent,
    ).toBe("Its call isn't in this conversation's transcript.")
    expect(button()?.textContent).toBe('Show in transcript')
  })

  it("says the earlier messages didn't load when the search failed, and tries again", async () => {
    const answers: Array<'failed' | 'shown'> = ['failed', 'shown']
    const onShowInTranscript = vi.fn(async () => answers.shift() ?? 'shown')
    const file = shellFile('ready\n')
    const props = await render({
      readShell: file.readShell,
      onShowInTranscript,
    })
    const button = () =>
      document.body.querySelector<HTMLButtonElement>(
        '[data-background-action="show-in-transcript"]',
      )
    await act(() => button()?.click())
    expect(props.onClose).not.toHaveBeenCalled()
    expect(
      document.body.querySelector('[data-background-call-failed]')?.textContent,
    ).toBe("The earlier messages didn't load, so its call wasn't found.")
    expect(button()?.textContent).toBe('Try again')
    await act(() => button()?.click())
    expect(onShowInTranscript).toHaveBeenCalledTimes(2)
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
