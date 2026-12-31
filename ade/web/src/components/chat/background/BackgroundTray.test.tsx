// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { BackgroundCallAttachment } from './BackgroundCallAttachment'
import { BackgroundList, BackgroundTray } from './BackgroundTray'
import type { BackgroundItem, MonitorEvent } from './background-items'
import { BackgroundStore, BackgroundStoreContext } from './background-store'
import { MonitorCard } from './MonitorCard'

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

  it("cancels the row's pointerdown (so the tap does not take the composer's caret) and opens the sheet on click", async () => {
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

  it('paints the status red for a nonzero exit and lost, words and dot; the rest stays muted (as the apps)', async () => {
    const ended = (extra: Partial<BackgroundItem>) =>
      item({ startedAtMs: T0, endedAtMs: T0 + 15_000, ...extra })
    await act(() =>
      root.render(
        <BackgroundList
          items={[
            ended({ id: 'b1', state: 'exited', exitCode: 1 }),
            ended({ id: 'b2', n: 2, state: 'lost' }),
            ended({ id: 'b3', n: 3, state: 'exited', exitCode: 0 }),
            item({ id: 'b4', n: 4 }),
          ]}
          now={NOW}
          onOpen={vi.fn()}
          onStop={vi.fn()}
          stopError={none}
        />,
      ),
    )
    const status = (id: string) =>
      container.querySelector(
        `[data-background-row="${id}"] [data-background-status]`,
      )
    expect(status('b1')?.textContent).toBe('Exited 1 · 15 s')
    expect(status('b1')?.className).toContain('text-alert')
    expect(status('b2')?.textContent).toBe('Lost')
    expect(status('b2')?.className).toContain('text-alert')
    expect(status('b3')?.textContent).toBe('Exited 0 · 15 s')
    expect(status('b3')?.className ?? '').not.toContain('text-alert')
    expect(status('b4')?.className ?? '').not.toContain('text-alert')
  })

  it('shows no credential of a command, in the list or on a live monitor card', async () => {
    const command = 'curl -u me:hunter2 x.dev'
    const bare = { command, description: undefined }
    await act(() =>
      root.render(
        <>
          <BackgroundList
            items={[item({ command }), item({ id: 'b2', n: 2, ...bare })]}
            now={NOW}
            onOpen={vi.fn()}
            onStop={vi.fn()}
            stopError={none}
          />
          {[monitor, { ...monitor, id: 'm2' }].map((shown, i) => (
            <MonitorCard
              key={shown.id}
              item={{ ...shown, ...(i === 0 ? { command } : bare) }}
              events={[]}
              now={NOW}
              onOpen={vi.fn()}
              onStop={vi.fn()}
            />
          ))}
        </>,
      ),
    )
    const masked = 'curl -u me:••• x.dev'
    const text = (selector: string) =>
      container.querySelector(selector)?.textContent
    expect(text('[data-background-row="b1"]')).toContain(`${masked} · 4:12`)
    expect(text('[data-background-row="b2"]')).toContain(`${masked} · 4:12`)
    expect(text('[data-monitor-card="m1"] [data-monitor-meta]')).toBe(
      `7 events · 4:12 · ${masked}`,
    )
    expect(text('[data-monitor-card="m2"]')).toContain(`Monitoring · ${masked}`)
    // Nor in a title or a label.
    expect(container.innerHTML).not.toContain('hunter2')
  })

  it('Stop asks; a stopping row says "Stopping" on a busy button that ignores clicks; a refused one says why', async () => {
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
    const stopping = container.querySelector<HTMLButtonElement>(
      '[data-background-stop="b2"]',
    )
    expect(stopping?.getAttribute('aria-label')).toBe('Stopping shell 2')
    expect(stopping?.getAttribute('aria-disabled')).toBe('true')
    expect(stopping?.getAttribute('aria-busy')).toBe('true')
    expect(stopping?.hasAttribute('data-background-stopping')).toBe(true)
    await act(() => stopping?.click())
    await act(() => stopping?.click())
    expect(onStop).toHaveBeenCalledTimes(1)
    expect(
      container.querySelector('[data-background-row="b2"]')?.textContent,
    ).toContain('npm run dev · Stopping · 4:12')
    expect(
      container.querySelector('[data-background-row="b1"] [role="alert"]')
        ?.textContent,
    ).toBe("Couldn't stop it: the agent refused")
  })

  it('keeps keyboard focus on Stop while the item stops (the same button, now busy)', async () => {
    const draw = (state: BackgroundItem['state']) =>
      root.render(
        <BackgroundList
          items={[item({ state })]}
          now={NOW}
          onOpen={vi.fn()}
          onStop={vi.fn()}
          stopError={none}
        />,
      )
    await act(() => draw('running'))
    const stop = container.querySelector<HTMLButtonElement>(
      '[data-background-stop="b1"]',
    )
    stop?.focus()
    await act(() => draw('stopping'))
    expect(container.querySelector('[data-background-stop="b1"]')).toBe(stop)
    expect(document.activeElement).toBe(stop)
  })
})

describe('BackgroundCallAttachment', () => {
  const ev = (seq: number, line: string): MonitorEvent => ({
    seq,
    atMs: T0 + seq * 1000,
    line,
  })
  /** A store holding these items, no engine behind it; stop and open spied. */
  function storeOf(items: BackgroundItem[], events: MonitorEvent[] = []) {
    const store = new BackgroundStore('s_1', 'claude-code')
    store.seed({
      items,
      events: Object.fromEntries(items.map((i) => [i.id, events])),
    })
    const stop = vi.fn(async (_id: string) => {})
    const open = vi.fn((_id: string) => {})
    store.stop = stop
    store.openView = open
    return { store, stop, open }
  }

  it('draws nothing outside a followed conversation, or for another call', async () => {
    await act(() =>
      root.render(<BackgroundCallAttachment functionCallId="toolu_1" />),
    )
    expect(container.innerHTML).toBe('')
    await act(() =>
      root.render(
        <BackgroundStoreContext.Provider value={storeOf([item()]).store}>
          <BackgroundCallAttachment functionCallId="toolu_other" />
        </BackgroundStoreContext.Provider>,
      ),
    )
    expect(container.innerHTML).toBe('')
  })

  it("puts the shell's chip under its call, which opens its output", async () => {
    const { store, open } = storeOf([item({ n: 2 })])
    await act(() =>
      root.render(
        <BackgroundStoreContext.Provider value={store}>
          <BackgroundCallAttachment functionCallId="toolu_1" />
        </BackgroundStoreContext.Provider>,
      ),
    )
    const chip = container.querySelector<HTMLButtonElement>(
      '[data-background-chip="b1"]',
    )
    expect(chip?.textContent).toBe('Running in background · shell 2')
    expect(chip?.dataset.tone).toBe('live')
    await act(() => chip?.click())
    expect(open).toHaveBeenCalledWith('b1')
  })

  it('puts the live monitor card under the Monitor call: its last events, Open and Stop', async () => {
    const { store, stop, open } = storeOf(
      [monitor],
      [ev(1, 'build started'), ev(2, 'rollout 1/3 healthy')],
    )
    await act(() =>
      root.render(
        <BackgroundStoreContext.Provider value={store}>
          <BackgroundCallAttachment functionCallId="toolu_m" />
        </BackgroundStoreContext.Provider>,
      ),
    )
    const card = container.querySelector('[data-monitor-card="m1"]')
    expect(card?.textContent).toContain('Monitoring · Watch the deploy logs')
    // Counts first, the command last (it is what truncates), as in the apps.
    expect(card?.querySelector('[data-monitor-meta]')?.textContent).toMatch(
      /^7 events · [\d:]+ · kubectl logs -f deploy\/api$/,
    )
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
    expect(stop).toHaveBeenCalledWith('m1')
    await act(() =>
      container
        .querySelector<HTMLButtonElement>('[data-monitor-action="open"]')
        ?.click(),
    )
    expect(open).toHaveBeenCalledWith('m1')
  })

  it("keeps the card's Stop button (busy, focused) while the monitor stops", async () => {
    const { store, stop } = storeOf([monitor])
    await act(() =>
      root.render(
        <BackgroundStoreContext.Provider value={store}>
          <BackgroundCallAttachment functionCallId="toolu_m" />
        </BackgroundStoreContext.Provider>,
      ),
    )
    const button = container.querySelector<HTMLButtonElement>(
      '[data-monitor-action="stop"]',
    )
    button?.focus()
    await act(() => store.seed({ items: [{ ...monitor, state: 'stopping' }] }))
    const busy = container.querySelector<HTMLButtonElement>(
      '[data-monitor-action="stop"]',
    )
    expect(busy).toBe(button)
    expect(document.activeElement).toBe(button)
    expect(busy?.textContent).toBe('Stopping')
    expect(busy?.getAttribute('aria-disabled')).toBe('true')
    await act(() => busy?.click())
    expect(stop).not.toHaveBeenCalled()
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
        <BackgroundStoreContext.Provider
          value={storeOf([ended], [ev(34, 'rollout 3/3 healthy · done')]).store}
        >
          <BackgroundCallAttachment functionCallId="toolu_m" />
        </BackgroundStoreContext.Provider>,
      ),
    )
    const card = container.querySelector('[data-monitor-card="m1"]')
    expect(card?.tagName).toBe('BUTTON')
    expect(card?.textContent).toContain('Ended · 34 events · 12 min')
    expect(card?.textContent).toContain('rollout 3/3 healthy · done')
    expect(card?.querySelector('[data-monitor-action]')).toBeNull()
    // Ended well: neutral, no green (W2-P22).
    const outcome = card?.querySelector('[data-monitor-outcome]')
    expect(outcome?.getAttribute('data-monitor-outcome')).toBe('ended')
    expect(outcome?.className).toContain('text-ink-faint')
    expect(card?.querySelector('[data-background-tone="ok"]')).toBeNull()
  })

  it('folds a lost monitor to one red line (W2-P22)', async () => {
    const lost = {
      ...monitor,
      state: 'lost' as const,
      eventCount: 10,
      endedAtMs: T0 + 32_000,
    }
    await act(() =>
      root.render(
        <BackgroundStoreContext.Provider
          value={storeOf([lost], [ev(10, 'Normal Scheduled pod/api')]).store}
        >
          <BackgroundCallAttachment functionCallId="toolu_m" />
        </BackgroundStoreContext.Provider>,
      ),
    )
    const outcome = container.querySelector(
      '[data-monitor-card="m1"] [data-monitor-outcome]',
    )
    expect(outcome?.textContent).toBe('Lost · 10 events · 32 s')
    expect(outcome?.getAttribute('data-monitor-outcome')).toBe('alert')
    expect(outcome?.className).toContain('text-alert')
  })
})
