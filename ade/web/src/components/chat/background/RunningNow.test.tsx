// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'
import { buildActiveSubagentChipModel } from '../active-subagents'
import { BackgroundCallAttachment } from './BackgroundCallAttachment'
import type { BackgroundItem, MonitorEvent } from './background-items'
import { BackgroundStore, BackgroundStoreContext } from './background-store'
import { MonitorCard } from './MonitorCard'
import {
  RunningList,
  RunningNow,
  type RunningNowProps,
  somethingRuns,
} from './RunningNow'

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

const agent = (
  id: string,
  extra: Partial<Conversation> = {},
): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: T0,
  updatedAt: T0,
  parentId: 'root',
  status: 'working',
  ...extra,
})
const agentsOf = (...conversations: Conversation[]) =>
  buildActiveSubagentChipModel(conversations, 'root', 'connected')

const watching = {
  observer: {
    id: 'obs_1',
    functionId: 'state::on-changed',
    label: 'Failed deliveries',
    delivery: { kind: 'notify' as const },
    fired: false,
  },
}

const draw = (props: Partial<RunningNowProps>) =>
  act(() =>
    root.render(
      <RunningNow
        items={[]}
        now={NOW}
        onOpen={vi.fn()}
        onStop={vi.fn()}
        stopError={none}
        {...props}
      />,
    ),
  )
const row = () =>
  container.querySelector<HTMLButtonElement>('[data-background-tray]')

describe('RunningNow', () => {
  it('has something to say only while something goes on', () => {
    const exited = item({ state: 'exited', exitCode: 0, endedAtMs: NOW })
    expect(somethingRuns({ items: [exited] })).toBe(false)
    expect(somethingRuns({ items: [item()] })).toBe(true)
    expect(somethingRuns({ items: [], observers: [watching] })).toBe(true)
    const done = agentsOf(agent('done', { status: 'done' }))
    expect(somethingRuns({ items: [], agents: done })).toBe(false)
    const failed = agentsOf(agent('failed', { status: 'error' }))
    expect(somethingRuns({ items: [], agents: failed })).toBe(true)
  })

  it('counts the background work, with the oldest clock', async () => {
    await draw({
      items: [
        item(),
        item({ id: 'b2', n: 2, startedAtMs: T0 + 60_000 }),
        monitor,
      ],
    })
    expect(row()?.textContent).toBe('2 shells · 1 monitor4m 12s')
    expect(row()?.getAttribute('aria-label')).toBe(
      'Running now: 2 shells, 1 monitor. Show them',
    )
  })

  it('names the sub-agents first and counts the rest beside them', async () => {
    await draw({
      agents: agentsOf(
        agent('one'),
        agent('two'),
        agent('broken', { status: 'error' }),
      ),
      items: [item()],
      observers: [watching],
    })
    expect(row()?.textContent).toBe('2 agents111')
    expect(row()?.getAttribute('aria-label')).toBe(
      'Running now: 2 agents, 1 needs attention, 1 shell, 1 observer. Show them',
    )
  })

  it('says when the observers last saw something', async () => {
    await draw({
      observers: [{ ...watching, lastEventAt: Date.now() - 120_000 }],
    })
    expect(row()?.textContent).toBe('Watching 12m ago')
  })

  it('keeps an agent that failed in sight once nothing else runs', async () => {
    await draw({ agents: agentsOf(agent('broken', { status: 'error' })) })
    expect(row()?.textContent).toBe('1 agent needs attention')
  })

  it('opens the list, and a row opens its output and closes it', async () => {
    const onOpen = vi.fn()
    await draw({ items: [item(), monitor], onOpen })
    await act(() => row()?.click())
    expect(document.body.querySelector('[data-background-list]')).not.toBeNull()
    const open = document.body.querySelector<HTMLButtonElement>(
      '[data-background-row="b1"] button',
    )
    await act(() => open?.click())
    expect(onOpen).toHaveBeenCalledWith('b1')
    expect(row()?.getAttribute('aria-expanded')).toBe('false')
  })
})

describe('RunningNow on a phone', () => {
  beforeEach(() => {
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: true,
      media: query,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
  })

  it("cancels the row's pointerdown (so the tap does not take the composer's caret) and opens the sheet on click", async () => {
    await draw({ items: [item(), monitor] })
    const down = new Event('pointerdown', { bubbles: true, cancelable: true })
    row()?.dispatchEvent(down)
    expect(down.defaultPrevented).toBe(true)
    await act(() => row()?.click())
    expect(row()?.getAttribute('aria-expanded')).toBe('true')
    expect(document.body.querySelector('[data-background-list]')).not.toBeNull()
  })
})

describe('RunningList', () => {
  const list = (props: Partial<RunningNowProps>) =>
    act(() =>
      root.render(
        <RunningList
          items={[]}
          now={NOW}
          onOpen={vi.fn()}
          onStop={vi.fn()}
          stopError={none}
          {...props}
        />,
      ),
    )
  const text = (selector: string) =>
    container.querySelector(selector)?.textContent

  it('groups what goes on, each row with its state and its clock', async () => {
    await list({
      agents: agentsOf(
        agent('reviewer', {
          subagentAppearance: {
            name: 'Reviewer',
            icon: 'review',
            color: 'blue',
          },
        }),
      ),
      observers: [watching],
      items: [
        item(),
        item({
          id: 'b2',
          n: 2,
          description: 'Build the API image',
          state: 'exited',
          exitCode: 0,
          endedAtMs: NOW - 20_000,
        }),
        monitor,
      ],
    })
    expect(
      [...container.querySelectorAll('[data-background-group] h3')].map(
        (name) => name.textContent,
      ),
    ).toEqual([
      'Agents1',
      'Observers1',
      'Shells1',
      'Monitors1',
      'Just finished1',
    ])
    expect(text('[data-session-id="reviewer"]')).toContain('ReviewerWorking')
    expect(text('[data-observer-id="obs_1"]')).toBe(
      'Failed deliveriesWatching · no events yet',
    )
    expect(text('[data-background-row="b1"]')).toBe(
      'Start the dev servernpm run dev · 4m 12s',
    )
    expect(text('[data-background-row="m1"]')).toContain(
      'rollout 2/3 healthy · 4m 12s',
    )
    expect(text('[data-background-row="b2"]')).toBe(
      'Build the API imageExited 0 · 20s ago',
    )
    expect(
      container.querySelector(
        '[data-background-row="b2"] [data-background-stop]',
      ),
    ).toBeNull()
  })

  it('opens a sub-agent, and an observer, by its row', async () => {
    const onOpenAgent = vi.fn()
    const onOpenObserver = vi.fn()
    await list({
      agents: agentsOf(
        agent('child', {
          subagentAppearance: {
            name: 'Frontend',
            icon: 'code',
            color: 'purple',
          },
        }),
      ),
      observers: [watching],
      onOpenAgent,
      onOpenObserver,
    })
    const open = container.querySelector<HTMLButtonElement>(
      '[aria-label="Open Frontend sub-agent in a new panel (working)"]',
    )
    expect(open?.querySelector('[data-color="purple"]')).not.toBeNull()
    expect(open?.querySelector('[data-agent-symbol="code"]')).not.toBeNull()
    await act(() => open?.click())
    expect(onOpenAgent).toHaveBeenCalledWith('child')
    await act(() =>
      container
        .querySelector<HTMLButtonElement>('[data-observer-id] button')
        ?.click(),
    )
    expect(onOpenObserver).toHaveBeenCalledWith('obs_1')
  })

  it('has the agents that failed or were stopped, and not the ones that are done', async () => {
    await list({
      agents: agentsOf(
        agent('failed', { status: 'error' }),
        agent('stopped', { status: 'done', statusReason: 'stopped by user' }),
        agent('done', { status: 'done' }),
      ),
    })
    expect(
      [...container.querySelectorAll<HTMLElement>('[data-session-id]')].map(
        (shown) => [shown.dataset.sessionId, shown.dataset.status],
      ),
    ).toEqual([
      ['failed', 'failed'],
      ['stopped', 'stopped'],
    ])
    expect(text('[data-session-id="failed"] [data-tone="alert"]')).toContain(
      'Needs attention',
    )
  })

  it('says when there are more sub-agents than it reads', async () => {
    await list({
      agents: agentsOf(
        ...Array.from({ length: 513 }, (_, index) =>
          agent(`a-${index}`, { createdAt: index }),
        ),
      ),
    })
    expect(text('[data-background-list]')).toContain(
      'There are more than this list reads.',
    )
  })

  it('is red for a nonzero exit and lost, words and mark; the rest stays faint (as the apps)', async () => {
    const ended = (extra: Partial<BackgroundItem>) =>
      item({ startedAtMs: T0, endedAtMs: NOW - 15_000, ...extra })
    await list({
      items: [
        ended({ id: 'b1', state: 'exited', exitCode: 1 }),
        ended({ id: 'b2', n: 2, state: 'lost' }),
        ended({ id: 'b3', n: 3, state: 'exited', exitCode: 0 }),
        item({ id: 'b4', n: 4 }),
      ],
    })
    const red = (id: string) =>
      text(`[data-background-row="${id}"] [data-tone="alert"]`)
    expect(red('b1')).toBe('Exited 1 · 15s ago')
    expect(red('b2')).toBe('Lost · 15s ago')
    expect(red('b3')).toBeUndefined()
    expect(red('b4')).toBeUndefined()
  })

  it('shows no credential of a command, in the list or on a live monitor card', async () => {
    const command = 'curl -u me:hunter2 x.dev'
    const bare = { command, description: undefined }
    await act(() =>
      root.render(
        <>
          <RunningList
            items={[item({ command }), item({ id: 'b2', n: 2, ...bare })]}
            now={NOW}
            onOpen={vi.fn()}
            onStop={vi.fn()}
            stopError={none}
          />
          <MonitorCard
            item={{ ...monitor, ...bare }}
            events={[]}
            now={NOW}
            onOpen={vi.fn()}
            onStop={vi.fn()}
          />
        </>,
      ),
    )
    const masked = 'curl -u me:••• x.dev'
    expect(text('[data-background-row="b1"]')).toContain(`${masked} · 4m 12s`)
    expect(text('[data-background-row="b2"]')).toContain(`${masked} · 4m 12s`)
    expect(text('[data-monitor-card="m1"]')).toContain(masked)
    // Nor in a title or a label.
    expect(container.innerHTML).not.toContain('hunter2')
  })

  it('Stop asks; a stopping row says "Stopping" on a busy button that ignores clicks; a refused one says why', async () => {
    const onStop = vi.fn()
    await act(() =>
      root.render(
        <RunningList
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
    ).toContain('Stopping · 4m 12s')
    expect(
      container.querySelector('[data-background-row="b1"] [role="alert"]')
        ?.textContent,
    ).toBe("Couldn't stop it: the agent refused")
  })

  it('keeps keyboard focus on Stop while the item stops (the same button, now busy)', async () => {
    const draw = (state: BackgroundItem['state']) =>
      root.render(
        <RunningList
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

  it("puts the shell's line under its call, which opens its output", async () => {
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
    expect(card?.textContent).toContain('Watch the deploy logs')
    expect(card?.querySelector('[data-monitor-meta]')?.textContent).toMatch(
      /^7 events · [\dhms ]+$/,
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
    expect(busy?.getAttribute('aria-label')).toBe(
      'Stopping the monitor Watch the deploy logs',
    )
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
    expect(card?.textContent).toContain('Ended · 34 events · 12m 00s')
    expect(card?.textContent).toContain('rollout 3/3 healthy · done')
    expect(card?.querySelector('[data-monitor-action]')).toBeNull()
    // Ended well: neutral, no green (W2-P22).
    expect(card?.getAttribute('data-monitor-outcome')).toBe('ended')
    expect(card?.getAttribute('data-tone')).toBe('ended')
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
    const card = container.querySelector('[data-monitor-card="m1"]')
    expect(card?.textContent).toContain('Lost · 10 events · 32s')
    expect(card?.getAttribute('data-tone')).toBe('alert')
  })
})
