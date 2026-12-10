// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { BackgroundCallAttachment } from './BackgroundCallAttachment'
import { BackgroundList, BackgroundTray } from './BackgroundTray'
import {
  type BackgroundCalls,
  BackgroundCallsContext,
} from './background-context'
import type { BackgroundItem, MonitorEvent } from './background-items'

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
    bytes: 0,
    lastLine: 'POST /webhooks/deliver 202 38 ms',
    ...extra,
  }
}

const monitor = item({
  id: 'm1',
  kind: 'monitor',
  n: 1,
  toolCallId: 'toolu_m',
  command: 'kubectl logs -f deploy/api',
  description: 'Watch the deploy logs',
  eventCount: 7,
  lastLine: 'rollout 2/3 healthy',
})

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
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

const none = () => undefined

describe('BackgroundTray', () => {
  it('shows nothing while nothing runs', async () => {
    await act(() =>
      root.render(
        <BackgroundTray
          items={[item({ state: 'exited', exitCode: 0, endedAtMs: NOW })]}
          now={NOW}
          onOpen={vi.fn()}
          onStop={vi.fn()}
          stopError={none}
        />,
      ),
    )
    expect(container.innerHTML).toBe('')
  })

  it('counts what runs, with the oldest clock', async () => {
    await act(() =>
      root.render(
        <BackgroundTray
          items={[
            item(),
            item({ id: 'b2', n: 2, startedAtMs: T0 + 60_000 }),
            monitor,
          ]}
          now={NOW}
          onOpen={vi.fn()}
          onStop={vi.fn()}
          stopError={none}
        />,
      ),
    )
    const row = container.querySelector('[data-background-tray]')
    expect(row?.textContent).toBe('2 shells · 1 monitor4:12')
    expect(row?.getAttribute('aria-label')).toBe(
      'Background: 2 shells · 1 monitor running. Show them',
    )
  })

  it('opens the list above it, and a row opens its output', async () => {
    const onOpen = vi.fn()
    await act(() =>
      root.render(
        <BackgroundTray
          items={[item(), monitor]}
          now={NOW}
          onOpen={onOpen}
          onStop={vi.fn()}
          stopError={none}
        />,
      ),
    )
    const row = container.querySelector<HTMLButtonElement>(
      '[data-background-tray]',
    )
    await act(() => row?.click())
    const list = document.body.querySelector('[data-background-list]')
    expect(list).not.toBeNull()
    const open = document.body.querySelector<HTMLButtonElement>(
      '[data-background-row="b1"] button',
    )
    await act(() => open?.click())
    expect(onOpen).toHaveBeenCalledWith('b1')
  })
})

describe('BackgroundTray on a phone', () => {
  beforeEach(() => {
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: true,
      media: query,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
  })

  it("opens a sheet, and a tap on the row keeps the composer's caret", async () => {
    await act(() =>
      root.render(
        <BackgroundTray
          items={[item(), monitor]}
          now={NOW}
          onOpen={vi.fn()}
          onStop={vi.fn()}
          stopError={none}
        />,
      ),
    )
    const row = container.querySelector<HTMLButtonElement>(
      '[data-background-tray]',
    )
    const down = new Event('pointerdown', { bubbles: true, cancelable: true })
    row?.dispatchEvent(down)
    expect(down.defaultPrevented).toBe(true)
    await act(() => row?.click())
    expect(row?.getAttribute('aria-expanded')).toBe('true')
    expect(document.body.querySelector('[data-background-list]')).not.toBeNull()
  })
})

describe('BackgroundList', () => {
  it('groups shells and monitors, each row with its command, clock and last line', async () => {
    await act(() =>
      root.render(
        <BackgroundList
          items={[
            item(),
            item({
              id: 'b2',
              n: 2,
              description: 'Build the API image',
              command: 'docker build -t acme/api .',
              state: 'exited',
              exitCode: 0,
              startedAtMs: T0,
              endedAtMs: T0 + 60_000,
              lastLine: undefined,
            }),
            monitor,
          ]}
          now={NOW}
          onOpen={vi.fn()}
          onStop={vi.fn()}
          stopError={none}
        />,
      ),
    )
    const groups = [
      ...container.querySelectorAll('[data-background-group]'),
    ].map((g) => g.querySelector('h3')?.textContent)
    expect(groups).toEqual(['Shells · 1 running', 'Monitors · 1 running'])
    const dev = container.querySelector('[data-background-row="b1"]')
    expect(dev?.textContent).toContain('Start the dev server')
    expect(dev?.textContent).toContain('npm run dev · 4:12')
    expect(dev?.textContent).toContain('POST /webhooks/deliver 202 38 ms')
    const build = container.querySelector('[data-background-row="b2"]')
    expect(build?.textContent).toContain(
      'docker build -t acme/api . · Exited 0 · 1 min',
    )
    expect(build?.querySelector('[data-background-stop]')).toBeNull()
    expect(
      container.querySelector('[data-background-row="m1"]')?.textContent,
    ).toContain('7 events · 4:12')
  })

  it('Stop asks once; a stopping row says "Stopping…"; a refused one says why', async () => {
    const onStop = vi.fn()
    await act(() =>
      root.render(
        <BackgroundList
          items={[item(), item({ id: 'b2', n: 2, state: 'stopping' })]}
          now={NOW}
          onOpen={vi.fn()}
          onStop={onStop}
          stopError={(id) => (id === 'b1' ? 'the agent refused' : undefined)}
        />,
      ),
    )
    const stop = container.querySelector<HTMLButtonElement>(
      '[data-background-stop="b1"]',
    )
    expect(stop?.getAttribute('aria-label')).toBe('Stop shell 1')
    await act(() => stop?.click())
    expect(onStop).toHaveBeenCalledWith('b1')
    expect(
      container.querySelector(
        '[data-background-row="b2"] [data-background-stopping]',
      )?.textContent,
    ).toBe('Stopping…')
    expect(
      container.querySelector('[data-background-row="b1"] [role="alert"]')
        ?.textContent,
    ).toBe("Couldn't stop it: the agent refused")
  })
})

describe('BackgroundCallAttachment', () => {
  const ev = (seq: number, line: string): MonitorEvent => ({
    seq,
    atMs: T0 + seq * 1000,
    line,
  })
  function calls(
    items: BackgroundItem[],
    events: MonitorEvent[] = [],
  ): BackgroundCalls {
    return {
      byToolCallId: new Map(items.map((i) => [i.toolCallId, i])),
      events: () => events,
      stopError: () => undefined,
      open: vi.fn(),
      stop: vi.fn(async () => {}),
    }
  }

  it('draws nothing outside a followed conversation, or for another call', async () => {
    await act(() =>
      root.render(<BackgroundCallAttachment functionCallId="toolu_1" />),
    )
    expect(container.innerHTML).toBe('')
    await act(() =>
      root.render(
        <BackgroundCallsContext.Provider value={calls([item()])}>
          <BackgroundCallAttachment functionCallId="toolu_other" />
        </BackgroundCallsContext.Provider>,
      ),
    )
    expect(container.innerHTML).toBe('')
  })

  it("puts the shell's chip under its call, which opens its output", async () => {
    const value = calls([item({ n: 2 })])
    await act(() =>
      root.render(
        <BackgroundCallsContext.Provider value={value}>
          <BackgroundCallAttachment functionCallId="toolu_1" />
        </BackgroundCallsContext.Provider>,
      ),
    )
    const chip = container.querySelector<HTMLButtonElement>(
      '[data-background-chip="b1"]',
    )
    expect(chip?.textContent).toBe('Running in background · shell 2')
    expect(chip?.dataset.tone).toBe('live')
    await act(() => chip?.click())
    expect(value.open).toHaveBeenCalledWith('b1')
  })

  it('puts the live monitor card under the Monitor call: its last events, Open and Stop', async () => {
    const value = calls(
      [monitor],
      [ev(1, 'build started'), ev(2, 'rollout 1/3 healthy')],
    )
    await act(() =>
      root.render(
        <BackgroundCallsContext.Provider value={value}>
          <BackgroundCallAttachment functionCallId="toolu_m" />
        </BackgroundCallsContext.Provider>,
      ),
    )
    const card = container.querySelector('[data-monitor-card="m1"]')
    expect(card?.textContent).toContain('Monitoring · Watch the deploy logs')
    expect(card?.textContent).toContain('kubectl logs -f deploy/api · 7 events')
    expect(
      [...(card?.querySelectorAll('[data-event-seq]') ?? [])].map(
        (row) => row.lastElementChild?.textContent,
      ),
    ).toEqual(['build started', 'rollout 1/3 healthy'])
    await act(() =>
      container
        .querySelector<HTMLButtonElement>('[data-monitor-action="stop"]')
        ?.click(),
    )
    expect(value.stop).toHaveBeenCalledWith('m1')
    await act(() =>
      container
        .querySelector<HTMLButtonElement>('[data-monitor-action="open"]')
        ?.click(),
    )
    expect(value.open).toHaveBeenCalledWith('m1')
  })

  it('folds an ended monitor to one line', async () => {
    const ended = {
      ...monitor,
      state: 'exited' as const,
      exitCode: 0,
      eventCount: 34,
      endedAtMs: T0 + 720_000,
    }
    await act(() =>
      root.render(
        <BackgroundCallsContext.Provider
          value={calls([ended], [ev(34, 'rollout 3/3 healthy · done')])}
        >
          <BackgroundCallAttachment functionCallId="toolu_m" />
        </BackgroundCallsContext.Provider>,
      ),
    )
    const card = container.querySelector('[data-monitor-card="m1"]')
    expect(card?.tagName).toBe('BUTTON')
    expect(card?.textContent).toContain('Ended · 34 events · 12 min')
    expect(card?.textContent).toContain('rollout 3/3 healthy · done')
    expect(card?.querySelector('[data-monitor-action]')).toBeNull()
  })
})
