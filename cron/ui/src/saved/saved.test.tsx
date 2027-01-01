// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act, type ReactElement, type ReactNode, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { type Editing, SavedSchedules, useSavedSchedules } from '.'
;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

type Props = Record<string, unknown> & { children?: ReactNode }

/** What the dialog's Escape, its ✕ or a press beside it does. */
let leave: (reason: string) => void = () => {}

// The console serves its components through its import map; the package throws
// when loaded directly. These stand-ins keep what a person can press and read.
vi.mock('@iii-dev/console-ui', async () => {
  const Through = ({ children }: Props) => <>{children}</>
  return {
    uiClasses: (await import('@iii-dev/console-ui/ui-classes')).default,
    Badge: ({ children }: Props) => <span>{children}</span>,
    Button: ({ variant: _variant, size: _size, ...props }: Props) => <button {...props} />,
    ConfirmDialog: ({ open, title, description, onConfirm }: Props) =>
      open ? (
        <>
          <p>{description as string}</p>
          <button type="button" onClick={onConfirm as () => void}>
            {`Yes: ${title}`}
          </button>
        </>
      ) : null,
    Input: ({ onChange, ...props }: Props) => (
      <input {...props} onChange={(event) => (onChange as (text: string) => void)(event.target.value)} />
    ),
    SegmentedControl: ({ options, onChange }: Props) =>
      (options as { value: string; label: string }[]).map(({ value, label }) => (
        <button key={value} type="button" onClick={() => (onChange as (value: string) => void)(value)}>
          {label}
        </button>
      )),
    Selector: ({ options, groups, value, onChange, ...props }: Props) => (
      <select
        aria-label={props['aria-label'] as string}
        value={(value as string) ?? ''}
        onChange={(event) => (onChange as (value: string) => void)(event.target.value)}
      >
        <option value="" />
        {(
          (options as { value: string; label: string }[]) ??
          (groups as { options: { value: string; label: string }[] }[]).flatMap((group) => group.options)
        ).map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
    ),
    ShadcnDialog: ({ children, onOpenChange }: Props) => {
      leave = (reason) => (onOpenChange as (open: boolean, details: { reason: string }) => void)(false, { reason })
      return <>{children}</>
    },
    ShadcnDialogContent: ({ children }: Props) => <div role="dialog">{children}</div>,
    ShadcnDialogTitle: ({ children }: Props) => <h2>{children}</h2>,
    ShadcnDialogDescription: ({ children }: Props) => <p>{children}</p>,
    ShadcnDialogFooter: Through,
    ShadcnDropdownMenu: Through,
    ShadcnDropdownMenuTrigger: ({ render }: { render: ReactElement }) => render,
    ShadcnDropdownMenuContent: Through,
    ShadcnDropdownMenuItem: ({ variant: _variant, ...props }: Props) => <button type="button" {...props} />,
    ShadcnDropdownMenuSeparator: () => null,
    Skeleton: () => <span>reading</span>,
    StatusPanel: ({ headline, detail, action, role }: Props) => (
      <div role={role as string}>
        {headline as string} {detail as string} {action as ReactNode}
      </div>
    ),
    Switch: (props: Props) => <input type="checkbox" {...props} />,
  }
})

const row = (id: string, over: Record<string, unknown> = {}) => ({
  id,
  origin: 'saved',
  name: `Schedule ${id}`,
  expression: '0 0 9 * * *',
  timezone: 'Asia/Tokyo',
  description: { kind: 'daily', times: ['09:00'], timezone: 'Asia/Tokyo' },
  enabled: true,
  next_at: Date.now() + 90 * 60_000,
  running: 0,
  revision: 7,
  target: { agent: { model: 'm', chat: `cron-${id}` } },
  ...over,
})

let schedules: Record<string, unknown>[]
let store: string
let cadence: string
let supportsOnlyIf: boolean | undefined
let refuse: Record<string, { code?: string; message: string }>
const asked = vi.fn((fn: string, payload: Record<string, unknown> = {}): Promise<unknown> => {
  const no = refuse[fn]
  if (no) return Promise.reject(Object.assign(new Error(no.message), no))
  if (fn === 'cron::schedules::update' && payload.webhook !== undefined) {
    const webhook = payload.webhook ? { ...(payload.webhook as object), endpoint: 'a'.repeat(64) } : undefined
    return Promise.resolve({ schedule: { id: payload.id, webhook } })
  }
  if (fn === 'secrets::get') return Promise.resolve(null)
  if (fn === 'secrets::set') return Promise.resolve({ name: payload.name })
  if (fn === 'cron::schedules::list') return Promise.resolve({ store, schedules })
  if (fn === 'engine::functions::list')
    return Promise.resolve({
      functions: [
        { function_id: 'acme::pending', namespace: 'shop' },
        { function_id: 'acme::pending', namespace: 'office' },
        { function_id: 'cron::schedules::run' },
        { function_id: 'harness::schedules::start_fresh' },
      ],
    })
  if (fn === 'cron::schedules::agents')
    return Promise.resolve({
      profiles: [{ id: 'ops', name: 'Operations', model: 'm' }],
      models: [
        { id: 'm', name: 'Model M' },
        { id: 'n', name: 'Model N' },
      ],
      harness: true,
      supports_only_if: supportsOnlyIf,
      last: { model: 'n' },
    })
  if (fn === 'cron::schedules::get') {
    const found = schedules.find(({ id }) => id === payload.id)
    const { agent } = (found?.target ?? {}) as { agent?: Record<string, unknown> }
    return Promise.resolve({
      schedule: { ...found, ...(agent ? { target: { agent: { ...agent, prompt: 'Look at it' } } } : {}) },
    })
  }
  if (fn === 'cron::schedules::preview') return Promise.resolve({ description: { kind: cadence } })
  if (fn === 'session::get') return Promise.resolve({ meta: { title: 'Keep the release moving' } })
  return Promise.resolve({})
})
const openConversation = vi.fn()
const host = {
  iii: { browserId: 'tab', call: asked, on: () => () => {}, observe: () => () => {} },
  chat: { openConversation },
} as unknown as Host

let root: Root
let view: HTMLElement
beforeEach(() => {
  schedules = []
  store = 'ready'
  cadence = 'custom'
  supportsOnlyIf = true
  refuse = {}
  asked.mockClear()
  openConversation.mockClear()
  view = document.createElement('div')
  document.body.append(view)
  root = createRoot(view)
})
afterEach(() => {
  act(() => root.unmount())
  view.remove()
})

function Page({ first = null, query = '' }: { first?: Editing | null; query?: string }) {
  const saved = useSavedSchedules(host)
  const [editing, setEditing] = useState(first)
  return (
    <SavedSchedules
      host={host}
      saved={saved}
      query={query}
      now={Date.now()}
      conversationId="main"
      editing={editing}
      onEdit={setEditing}
    />
  )
}
const render = (props: Parameters<typeof Page>[0] = {}) =>
  act(async () => {
    root.render(<Page {...props} />)
  })
const button = (text: string) =>
  [...view.querySelectorAll('button')].find(
    (el) => el.textContent?.trim() === text || el.getAttribute('aria-label') === text,
  ) as HTMLButtonElement
const press = (text: string) => act(async () => button(text).click())
const field = (label: string) => {
  const named = view.querySelector(`[aria-label="${label}"]`)
  const id = [...view.querySelectorAll('label')].find((el) => el.textContent === label)?.htmlFor
  return (named ?? document.getElementById(id ?? '')) as HTMLInputElement
}
const type = (label: string, value: string) =>
  act(async () => {
    const el = field(label)
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), 'value')?.set?.call(el, value)
    el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? 'change' : 'input', { bubbles: true }))
  })
const sent = (fn: string) => asked.mock.calls.filter(([name]) => name === fn).map(([, payload]) => payload)

describe('the list of saved schedules', () => {
  it('says when each runs, how it went, and opens its chat', async () => {
    schedules = [
      row('a', { fires: 4, last: { status: 'ok' } }),
      row('b', { fires: 1, last: { status: 'failed', error: 'no such model' } }),
      row('new', { last: { status: 'skipped' } }),
      row('fn', { target: { function_id: 'backup::run' } }),
      row('newer', { last: { status: 'postponed' } }),
    ]
    await render()
    const [a, b, never, fn, newer] = [...view.querySelectorAll('li')].map((li) => li.textContent ?? '')
    expect(a).toContain('Daily at')
    expect(a).toContain('Succeeded')
    expect(b).toContain('Failed')
    expect(b).toContain('no such model')
    // Its first run makes its chat.
    expect(never).not.toContain('Open its chat')
    expect(fn).toContain('calls backup::run')
    // A status of a newer worker is shown as it is.
    expect(newer).toContain('postponed')
    await press('Open its chat')
    expect(openConversation).toHaveBeenCalledWith('cron-a')
  })

  it('distinguishes an empty run from a failed check', async () => {
    schedules = [
      row('a', { fires: 1, last: { status: 'ok', nothing_to_do: true, reason: 'no orders' } }),
      row('b', { fires: 1, last: { status: 'failed', error: 'The check timed out. Run now skips the check.' } }),
    ]
    await render()
    const [a, b] = [...view.querySelectorAll('li')].map((li) => li.textContent ?? '')
    expect(a).toContain('Nothing to do')
    expect(a).toContain('no orders')
    expect(a).not.toContain('Open its chat')
    expect(b).toContain('Failed')
    expect(b).toContain('The check timed out. Run now skips the check.')
  })

  it('shows a fresh session even before a schedule is enabled', async () => {
    schedules = [row('a', { enabled: false, target: { agent: { model: 'm', each_run: 'fresh_session' } } })]
    await render()
    expect(view.querySelector('li')?.textContent).toContain('Each run starts fresh in its chat.')
  })

  it('says that a run had nothing to report, and leads to the latest of many chats', async () => {
    schedules = [
      row('a', {
        fires: 3,
        last: { status: 'ok', quiet: true, session_id: 'cron-a-3' },
        target: { agent: { each_run: 'new_chat' } },
      }),
    ]
    await render()
    expect(view.textContent).toContain('Nothing to report')
    await press('Open its latest chat')
    expect(openConversation).toHaveBeenCalledWith('cron-a-3')
    // The next one is in progress, and may wait for an answer there.
    schedules = [{ ...schedules[0], running: 1, running_ids: ['4'] }]
    await act(async () => root.render(null))
    await render()
    await press('Open its latest chat')
    expect(openConversation).toHaveBeenLastCalledWith('cron-a-4')
  })

  it('offers examples while there is none, and opens the editor on one', async () => {
    await render()
    expect(view.textContent).toContain('Start from an example')
    await press('Use the example Watch flaky tests')
    expect(field('Name').value).toBe('Watch flaky tests')
    expect(field('Every').value).toBe('360')
  })

  it('marks one that waits, and offers to run it anyway', async () => {
    schedules = [
      row('a', {
        waiting: { reason: 'limit', until: Date.now() + 3_600_000, provider_named: true, passed: 1 },
        last: { status: 'failed', error: 'limit reached' },
      }),
    ]
    await render()
    expect(view.textContent).toContain('Waits for the limit, goes on at ')
    expect(view.textContent).toContain('Waiting')
    expect(view.textContent).not.toMatch(/Failed|limit reached/)
    await press('Run now anyway')
    expect(sent('cron::schedules::run')).toEqual([{ id: 'a' }])
  })

  it('shows a scheduled message waiting for an answer', async () => {
    schedules = [row('a', { running: 1, waiting: { reason: 'answer', run_id: 'r1' } })]
    await render()
    expect(view.textContent).toContain('Waits until the question in its chat is answered · ')
    expect(view.textContent).toContain('Waiting')
    expect(view.textContent).not.toContain('Try again now')
  })

  it('has one whose run waits on its way tried again', async () => {
    const waiting = { reason: 'signed_out', until: Date.now() + 3_600_000, provider_named: false, run_id: 'r1' }
    schedules = [row('a', { running: 1, waiting })]
    await render()
    expect(view.textContent).toContain('Waits until somebody signs in')
    expect(view.textContent).toContain('Waiting')
    expect(view.textContent).not.toContain('Running')
    await press('Try again now')
    expect(sent('cron::schedules::run')).toEqual([{ id: 'a' }])
  })

  it('finds by name', async () => {
    schedules = [row('a'), row('b')]
    await render({ query: 'schedule B' })
    expect(view.querySelectorAll('li')).toHaveLength(1)
    await render({ query: 'nothing' })
    expect(view.textContent).toContain('No saved schedule is called that.')
    expect(view.textContent).not.toContain('Start from an example')
  })

  it('deletes only after asking', async () => {
    schedules = [row('a')]
    await render()
    await press('Delete')
    expect(sent('cron::schedules::delete')).toEqual([])
    expect(view.textContent).toContain('A run at work goes on, one that waits ends')
    await press('Yes: Delete Schedule a?')
    expect(sent('cron::schedules::delete')).toEqual([{ id: 'a' }])
  })

  it('lets one that cannot run only be deleted, and says why it cannot', async () => {
    schedules = [row('a', { broken: 'written by a newer version', expression: '', target: undefined, enabled: false })]
    await render()
    expect(view.textContent).toContain('written by a newer version')
    expect(button('Edit')).toBeUndefined()
    expect(button('Run now')).toBeUndefined()
    expect(button('Delete')).toBeDefined()
  })

  it('says when none can be saved, and offers no example then', async () => {
    for (const [is, text] of [
      ['none', 'Schedules cannot be saved'],
      ['starting', 'The state worker is starting'],
    ]) {
      store = is
      await act(async () => root.render(null))
      await render()
      expect(view.textContent).toContain(text)
      expect(view.textContent).not.toContain('Start from an example')
    }
  })

  it('says when the schedules cannot be read, and offers no example then', async () => {
    refuse['cron::schedules::list'] = { message: 'timed out' }
    await render()
    expect(view.textContent).toContain('timed out')
    expect(view.textContent).not.toContain('Start from an example')
  })
})

describe('the editor', () => {
  it('saves a new one without any agent in between', async () => {
    await render({ first: {} })
    // The latest schedule's model is chosen.
    expect(field('Runs as').value).toBe('model:n')
    await press('Save')
    expect(view.querySelector('[role="alert"]')?.textContent).toContain('Give it a name.')
    await type('Name', 'Morning')
    await type('Prompt', 'Look at it')
    await type('Timezone', 'Europe/Paris')
    await type('Run at', '08:30')
    await press('Sat')
    await press('Save')
    const [request] = sent('cron::schedules::create')
    expect(request).toMatchObject({
      name: 'Morning',
      expression: '0 30 8 * * Mon,Tue,Wed,Thu,Fri,Sat',
      timezone: 'Europe/Paris',
      target: { agent: { prompt: 'Look at it', model: 'n' } },
    })
    expect(view.querySelector('[role="dialog"]')).toBeNull()
    expect(asked.mock.calls.some(([fn]) => /^(harness|session::set)/.test(fn))).toBe(false)
  })

  it('makes one schedule, however often it is saved after a lost answer', async () => {
    await render({ first: { from: { name: 'A', prompt: 'Do it' } } })
    refuse['cron::schedules::create'] = { message: 'no answer' }
    await press('Save')
    expect(view.textContent).toContain('no answer')
    delete refuse['cron::schedules::create']
    await press('Save')
    const [first, second] = sent('cron::schedules::create')
    expect(first?.id).toMatch(/^[0-9a-f]{32}$/)
    expect(second).toEqual(first)
  })

  /** A new one whose answer was lost, and which the worker has all the same. */
  const lost = async (over: Record<string, unknown> = {}) => {
    await render({
      first: { from: { name: 'Before', prompt: 'Look at it', time: '09:00', days: [0, 1, 2, 3, 4, 5, 6] } },
    })
    await type('Timezone', 'Asia/Tokyo')
    refuse['cron::schedules::create'] = { message: 'no answer' }
    await press('Save')
    const id = sent('cron::schedules::create')[0]?.id as string
    refuse['cron::schedules::create'] = { code: 'ALREADY_EXISTS', message: 'another one has that id' }
    schedules = [row(id, { name: 'Before', target: { agent: { model: 'n' } }, ...over })]
    return id
  }

  it('changes the one a lost save made, when the draft was corrected since', async () => {
    const id = await lost()
    await type('Name', 'A')
    await press('Save')
    expect(sent('cron::schedules::update')).toEqual([{ id, revision: 7, name: 'A' }])
    expect(view.querySelector('[role="dialog"]')).toBeNull()
  })

  it('keeps what was typed when a try in between was refused', async () => {
    const id = await lost()
    const exists = refuse['cron::schedules::create']
    refuse['cron::schedules::create'] = { code: 'INVALID_EXPRESSION', message: 'no such time' }
    await type('Name', 'A')
    await press('Save')
    refuse['cron::schedules::create'] = exists
    await press('Save')
    expect(sent('cron::schedules::update')).toEqual([{ id, revision: 7, name: 'A' }])
  })

  it('does not take back what somebody else did to the one a lost save made', async () => {
    await lost({ revision: 8, enabled: false })
    await press('Save')
    expect(view.textContent).toContain('changed somewhere else')
    expect(field('Enabled').checked).toBe(false)
    await press('Save')
    expect(sent('cron::schedules::update')).toEqual([])
    expect(view.querySelector('[role="dialog"]')).toBeNull()
  })

  it('goes back to what was typed first when a later one was saved', async () => {
    const id = await lost()
    refuse['cron::schedules::update'] = { message: 'no answer' }
    await type('Name', 'A')
    await press('Save')
    // That one got through as well, and only its answer was lost.
    delete refuse['cron::schedules::update']
    schedules = [{ ...schedules[0], revision: 8, name: 'A' }]
    await type('Name', 'Before')
    await press('Save')
    expect(sent('cron::schedules::update').at(-1)).toEqual({ id, revision: 8, name: 'Before' })
  })

  it('shows what was typed back to how it was first, when somebody else changed it too', async () => {
    const id = await lost()
    refuse['cron::schedules::update'] = { message: 'no answer' }
    await type('Name', 'After')
    await press('Save')
    delete refuse['cron::schedules::update']
    schedules = [{ ...schedules[0], revision: 9, name: 'After', enabled: false }]
    await type('Name', 'Before')
    await press('Save')
    expect(view.textContent).toContain('changed somewhere else')
    expect([field('Name').value, field('Enabled').checked]).toEqual(['Before', false])
    await press('Save')
    expect(sent('cron::schedules::update').at(-1)).toEqual({ id, revision: 9, name: 'Before' })
  })

  it('takes over what somebody else changed when only the type of the times was', async () => {
    await lost({ revision: 9, enabled: false })
    await press('Every interval')
    await press('Save')
    expect(view.textContent).toContain('changed somewhere else')
    expect([Boolean(field('Every')), field('Enabled').checked]).toEqual([true, false])
  })

  it('asks about an expression that was not asked about when it was tried', async () => {
    await render({ first: { from: { name: 'A', prompt: 'Do it', expression: '0 0 9 30 12 * 2027' } } })
    refuse['cron::schedules::create'] = { message: 'no answer' }
    await press('Save')
    delete refuse['cron::schedules::create']
    cadence = 'once'
    await press('Expression')
    await press('Save')
    expect(sent('cron::schedules::create').at(-1)).toMatchObject({
      expression: '0 0 9 30 12 * 2027',
      missed: 'run_once',
    })
  })

  it('tries again to save an expression whose time has come meanwhile', async () => {
    cadence = 'once'
    await render({
      first: { from: { name: 'A', prompt: 'Do it', mode: 'expression', expression: '0 0 9 30 12 * 2027' } },
    })
    refuse['cron::schedules::create'] = { message: 'no answer' }
    await press('Save')
    delete refuse['cron::schedules::create']
    refuse['cron::schedules::preview'] = { code: 'NO_FUTURE_FIRE', message: 'nothing is left to run' }
    await press('Save')
    const [first, second] = sent('cron::schedules::create')
    expect(second).toEqual(first)
    expect(second?.missed).toBe('run_once')
    expect(view.querySelector('[role="dialog"]')).toBeNull()
  })

  it('is loading for who asked for it, not for each run that is told', async () => {
    let told = () => {}
    const on = (_id: string, handler: () => void) => {
      told = handler
      return () => {}
    }
    const live = { ...host, iii: { ...host.iii, on } } as unknown as Host
    const seen: boolean[] = []
    let again = () => {}
    const Probe = () => {
      const saved = useSavedSchedules(live)
      seen.push(saved.loading)
      again = saved.refresh
      return null
    }
    await act(async () => root.render(<Probe />))
    expect([seen[0], seen.at(-1)]).toEqual([true, false])
    seen.length = 0
    await act(async () => told())
    expect(seen).not.toContain(true)
    await act(async () => again())
    expect(seen).toContain(true)
    expect(seen.at(-1)).toBe(false)
  })

  it('shows what somebody else did to it before it saves what was typed since', async () => {
    const id = await lost({ revision: 8, enabled: false })
    await type('Name', 'A')
    await press('Save')
    expect(view.textContent).toContain('changed somewhere else')
    expect(field('Enabled').checked).toBe(false)
    expect(sent('cron::schedules::update')).toEqual([])
    await press('Save')
    expect(sent('cron::schedules::update')).toEqual([{ id, revision: 8, name: 'A' }])
  })

  it('asks before it throws away what was typed, and not for a stray press', async () => {
    await render({ first: {} })
    await act(async () => leave('outside-press'))
    expect(view.querySelector('[role="dialog"]')).not.toBeNull()
    await type('Prompt', 'A long text')
    await act(async () => leave('outside-press'))
    expect(button('Yes: Discard what you changed?')).toBeUndefined()
    await act(async () => leave('escape-key'))
    expect(field('Prompt').value).toBe('A long text')
    await press('Yes: Discard what you changed?')
    expect(view.querySelector('[role="dialog"]')).toBeNull()
  })

  it('leaves at once when nothing was typed', async () => {
    await render({ first: {} })
    await act(async () => leave('escape-key'))
    expect(view.querySelector('[role="dialog"]')).toBeNull()
  })

  it('offers a profile and no chat link when the first run was empty', async () => {
    schedules = [row('a', { fires: 1, last: { status: 'ok', nothing_to_do: true } })]
    await render({ first: { id: 'a' } })
    expect(field('Runs as').textContent).toContain('Operations')
    expect(button('Open its chat')).toBeUndefined()
  })

  it('keeps the existing chat after an empty run and offers no new profile', async () => {
    const last = { status: 'ok', nothing_to_do: true, previous_session_id: 'cron-a' }
    schedules = [row('a', { fires: 2, last })]
    await render({ first: { id: 'a' } })
    expect(field('Runs as').textContent).not.toContain('Operations')
    await press('Open its chat')
    expect(openConversation).toHaveBeenCalledWith('cron-a')
  })

  it('links to the last chat that ran when each run has its own', async () => {
    const last = { status: 'ok', nothing_to_do: true, previous_session_id: 'cron-a-1' }
    schedules = [row('a', { fires: 3, last, target: { agent: { each_run: 'new_chat' } } })]
    await render()
    await press('Open its latest chat')
    expect(openConversation).toHaveBeenCalledWith('cron-a-1')
  })

  it('offers no profile once the chat of its own is made', async () => {
    schedules = [row('a', { fires: 2 })]
    await render({ first: { id: 'a' } })
    expect(field('Runs as').textContent).toContain('Model N')
    expect(field('Runs as').textContent).not.toContain('Operations')
  })

  it('does not offer its own chat, or one that is not there, as a chosen one', async () => {
    schedules = [row('a', { target: { agent: { model: 'm', chat: 'main' } } })]
    await render({ first: { id: 'a' } })
    expect(field('Runs in').querySelectorAll('option')).toHaveLength(4)
    await act(async () => root.render(null))
    refuse['session::get'] = { message: 'no such chat' }
    await render({ first: {} })
    expect(field('Runs in').querySelectorAll('option')).toHaveLength(4)
  })

  it('can write into the open chat, which keeps its own model', async () => {
    await render({ first: { from: { name: 'A', prompt: 'Do it' } } })
    expect(field('Runs in').textContent).toContain('Keep the release moving')
    await type('Runs in', 'chat:main')
    expect(view.querySelector('[aria-label="Runs as"]')).toBeNull()
    await press('Save')
    expect(sent('cron::schedules::create')[0]?.target).toEqual({ agent: { prompt: 'Do it', session_id: 'main' } })
  })

  it('shows a saved one on its own clock, and sends only what changed', async () => {
    schedules = [row('a')]
    await render({ first: { id: 'a' } })
    expect(sent('cron::schedules::get').at(-1)).toEqual({ id: 'a', viewer_timezone: 'Asia/Tokyo' })
    expect(field('Prompt').value).toBe('Look at it')
    expect(field('Run at').value).toBe('09:00')
    await type('Run at', '10:15')
    await press('Save')
    expect(sent('cron::schedules::update')).toEqual([
      { id: 'a', revision: 7, expression: '0 15 10 * * *', timezone: 'Asia/Tokyo' },
    ])
  })

  it('asks for nothing when nothing was changed', async () => {
    schedules = [row('a')]
    await render({ first: { id: 'a' } })
    await press('Save')
    expect(sent('cron::schedules::update')).toEqual([])
    expect(view.querySelector('[role="dialog"]')).toBeNull()
  })

  it('does not take back what somebody else changed meanwhile', async () => {
    schedules = [row('a')]
    await render({ first: { id: 'a' } })
    await type('Name', 'Mine')
    refuse['cron::schedules::update'] = { code: 'REVISION_CONFLICT', message: 'revision 8' }
    schedules = [row('a', { revision: 8, enabled: false })]
    await press('Save')
    expect(field('Enabled').checked).toBe(false)
    delete refuse['cron::schedules::update']
    await press('Save')
    expect(sent('cron::schedules::update').at(-1)).toEqual({ id: 'a', revision: 8, name: 'Mine' })
  })

  it('asks the worker whether an expression is one time, which must not be lost', async () => {
    for (const [kind, missed] of [
      ['once', 'run_once'],
      ['custom', undefined],
    ]) {
      cadence = kind as string
      await render({
        first: { from: { name: 'A', prompt: 'Do it', mode: 'expression', expression: '0,0 0 9 30 12 * 2027' } },
      })
      await press('Save')
      const asked = sent('cron::schedules::preview').at(-1)
      expect(asked).toMatchObject({ expression: '0,0 0 9 30 12 * 2027' })
      expect(sent('cron::schedules::create').at(-1)?.missed).toBe(missed)
      await act(async () => root.unmount())
      root = createRoot(view)
    }
  })

  it('still renames one whose times are over, which the worker would not look at', async () => {
    refuse['cron::schedules::preview'] = { code: 'NO_FUTURE_FIRE', message: 'nothing is left to run' }
    const over = { expression: '0 0 9 * * Mon-Tue 2025', description: { kind: 'custom' } }
    schedules = [row('a', over)]
    await render({ first: { id: 'a' } })
    await type('Name', 'Mine')
    await press('Save')
    expect(sent('cron::schedules::update')).toEqual([{ id: 'a', revision: 7, name: 'Mine' }])
  })

  it('takes no change while a save is on its way, which would be lost', async () => {
    schedules = [row('a')]
    await render({ first: { id: 'a' } })
    await type('Name', 'Mine')
    let answered = () => {}
    asked.mockImplementationOnce(() => new Promise((resolve) => (answered = () => resolve({}))))
    await press('Save')
    await type('Name', 'Later')
    expect(field('Name').value).toBe('Mine')
    await act(async () => answered())
    expect(sent('cron::schedules::update')).toEqual([{ id: 'a', revision: 7, name: 'Mine' }])
    expect(view.querySelector('[role="dialog"]')).toBeNull()
  })

  it('keeps what was typed when it was changed somewhere else', async () => {
    schedules = [row('a')]
    await render({ first: { id: 'a' } })
    refuse['cron::schedules::update'] = { code: 'REVISION_CONFLICT', message: 'revision 8' }
    schedules = [row('a', { revision: 8, name: 'Theirs' })]
    await type('Name', 'Mine')
    await press('Save')
    expect(view.textContent).toContain('changed somewhere else')
    expect(field('Name').value).toBe('Mine')
    // Again, it goes on top of what is there by now.
    delete refuse['cron::schedules::update']
    await press('Save')
    expect(sent('cron::schedules::update').at(-1)).toEqual({ id: 'a', revision: 8, name: 'Mine' })
    expect(view.querySelector('[role="dialog"]')).toBeNull()
  })

  it('says that a model was left out when it was moved to another harness', async () => {
    schedules = [row('a')]
    await render({ first: { id: 'a' } })
    await type('Runs as', 'model:n')
    refuse['cron::schedules::update'] = { code: 'REVISION_CONFLICT', message: 'revision 8' }
    schedules = [row('a', { revision: 8, target: { agent: { harness: 'claude-code', model: 'opus' } } })]
    await press('Save')
    expect(view.querySelector('[role="alert"]')?.textContent).toContain('moved to another harness')
    expect(view.querySelector('[role="dialog"]')?.textContent).toContain('Its agent is claude-code, on opus.')
    // Nothing of it is left to save.
    delete refuse['cron::schedules::update']
    await press('Save')
    expect(sent('cron::schedules::update')).toHaveLength(1)
    expect(view.querySelector('[role="dialog"]')).toBeNull()
  })

  it('says so too when the model was chosen again after a lost save', async () => {
    await lost({ revision: 9, target: { agent: { harness: 'claude-code', model: 'opus' } } })
    await type('Runs as', 'model:m')
    await type('Runs as', 'model:n')
    await press('Save')
    expect(view.querySelector('[role="alert"]')?.textContent).toContain('moved to another harness')
    expect(view.querySelector('[role="dialog"]')?.textContent).toContain('Its agent is claude-code, on opus.')
  })

  it('checks only when asked, with a function and valid JSON', async () => {
    await render({ first: { from: { name: 'A', prompt: 'Do it' } } })
    expect(field('Only if').checked).toBe(false)
    expect(sent('engine::functions::list')).toHaveLength(0)
    await act(async () => field('Only if').click())
    expect(view.textContent).not.toContain('cron::schedules::run')
    expect(view.textContent).not.toContain('harness::schedules::start_fresh')
    await press('Save')
    expect(view.textContent).toContain('Choose a function for Only if')
    await type('Check function', JSON.stringify(['acme::pending', 'shop']))
    await type('Input (optional JSON)', '{')
    await press('Save')
    expect(view.textContent).toContain('must be JSON')
    expect(sent('cron::schedules::create')).toHaveLength(0)
    await type('Input (optional JSON)', '{"team":3}')
    await press('Save')
    expect(sent('cron::schedules::create')[0]?.target).toEqual({
      agent: {
        prompt: 'Do it',
        model: 'n',
        only_if: { function_id: 'acme::pending', namespace: 'shop', input: { team: 3 } },
      },
    })
  })

  it('can remove a saved check even when its function is away', async () => {
    const only_if = { function_id: 'offline::pending', input: [3] }
    schedules = [row('a', { target: { agent: { session_id: 'main', only_if } } })]
    refuse['engine::functions::list'] = { message: 'Unavailable' }
    await render({ first: { id: 'a' } })
    expect(field('Only if').checked).toBe(true)
    expect(field('Check function').value).toContain('offline::pending')
    expect(JSON.parse(field('Input (optional JSON)').value)).toEqual([3])
    await act(async () => field('Only if').click())
    await press('Save')
    expect(sent('cron::schedules::update')[0]?.target).toEqual({
      agent: { prompt: 'Look at it', session_id: 'main', only_if: null },
    })
  })

  it('leaves the check out on an older worker', async () => {
    schedules = [row('a')]
    supportsOnlyIf = undefined
    await render({ first: { id: 'a' } })
    expect(field('Only if')).toBeNull()
    await type('Prompt', 'New')
    await press('Save')
    expect(sent('cron::schedules::update')[0]?.target).toEqual({ agent: { prompt: 'New', model: 'm' } })
  })

  it('can start fresh each run in a single chat', async () => {
    await render({ first: { from: { name: 'A', prompt: 'Do it' } } })
    expect(field('Runs in').textContent).toContain('Same chat, fresh session')
    await type('Runs in', 'fresh_session')
    expect(view.textContent).toContain('Each run starts fresh in its chat.')
    await press('Save')
    expect(sent('cron::schedules::create')[0]?.target).toEqual({
      agent: { prompt: 'Do it', model: 'n', each_run: 'fresh_session' },
    })
  })

  it('can start a new chat for each run and stay quiet', async () => {
    await render({ first: { from: { name: 'A', prompt: 'Do it' } } })
    await type('Runs in', 'new_chat')
    await act(async () => field('Only tell me when it finds something').click())
    await press('Save')
    expect(sent('cron::schedules::create')[0]?.target).toEqual({
      agent: { prompt: 'Do it', model: 'n', each_run: 'new_chat', quiet: true },
    })
  })

  it('says which harness runs it instead of offering models of iii', async () => {
    schedules = [row('a', { target: { agent: { harness: 'claude-code', model: 'opus' } } })]
    await render({ first: { id: 'a' } })
    expect(view.querySelector('[role="dialog"]')?.textContent).toContain('Its agent is claude-code, on opus.')
    expect(view.querySelector('[aria-label="Runs as"]')).toBeNull()
  })

  it('shows no prompt for one that calls a function', async () => {
    schedules = [row('fn', { target: { function_id: 'backup::run' } })]
    await render({ first: { id: 'fn' } })
    expect(view.querySelector('[role="dialog"]')?.textContent).toContain('Calls backup::run')
    expect(view.textContent).not.toContain('Prompt')
    expect(field('Only if')).toBeNull()
    await type('Name', 'Backup')
    await press('Save')
    expect(sent('cron::schedules::update')).toEqual([{ id: 'fn', revision: 7, name: 'Backup' }])
  })

  it('can be tried again when it could not be read', async () => {
    schedules = [row('a')]
    refuse['cron::schedules::get'] = { message: 'timed out' }
    await render({ first: { id: 'a' } })
    expect(view.textContent).toContain('timed out')
    delete refuse['cron::schedules::get']
    await press('Try again')
    expect(field('Name').value).toBe('Schedule a')
  })
})

describe('signed webhooks', () => {
  const signature = 'github'
  const webhook = { signature, filters: [], endpoint: 'a'.repeat(64), generation: 'b'.repeat(64) }
  it('sends the key only to the vault, shows it once and signs the example interactively', async () => {
    schedules = [row('a')]
    await render()
    await press('Webhook')
    await act(async () => field('Enable webhook').click())
    await press('Add filter')
    await press('Save webhook')
    const [write] = sent('secrets::set')
    const generation = String(write?.name).slice('CRON_WEBHOOK_a_'.length)
    expect(generation).toMatch(/^[a-f0-9]{64}$/)
    expect(generation).not.toBe(webhook.endpoint)
    expect(sent('cron::schedules::update')).toEqual([
      {
        id: 'a',
        revision: 7,
        webhook: { signature, generation, filters: [{ path: 'body.action', op: 'equals', values: ['opened'] }] },
      },
    ])
    expect(write?.consumers).toEqual(['cron'])
    expect(write?.value).toMatch(/^cron:v1:[a-f0-9]{64}:end$/)
    const key = String(write?.value).slice(8, -4)
    expect(view.textContent).toContain(key)
    await type('Public webhook origin', 'https://hooks.example.org')
    const lines = [...view.querySelectorAll('code')].map((el) => el.textContent)
    expect(lines).toContain(`https://hooks.example.org/webhooks/cron/${webhook.endpoint}`)
    const curl = lines.find((line) => line?.includes('curl -i'))
    expect(curl).toContain('X-Hub-Signature-256: sha256=')
    expect(curl).not.toContain(key)
    await press('Done')
    expect(view.textContent).not.toContain(key)
  })

  it('reports a missing key, rotates it on request and disables with null', async () => {
    schedules = [row('a', { webhook })]
    await render()
    expect(view.textContent).toContain('Webhook needs a signing key')
    await press('Webhook')
    await press('New key')
    await type('Signing key', 'an example signing key')
    await type('Signature', 'plain')
    await press('Save webhook')
    expect(sent('secrets::set')[0]?.value).toBe('cron:v1:an example signing key:end')
    const generation = String(sent('secrets::set')[0]?.name).slice('CRON_WEBHOOK_a_'.length)
    expect(generation).not.toBe(webhook.generation)
    expect(sent('cron::schedules::update')[0]?.webhook).toEqual({ signature: 'plain', generation, filters: [] })
    await type('Public webhook origin', 'https://hooks.example.org')
    expect(view.textContent).toContain('X-Signature-256: $sig')
    await press('Done')
    await press('Webhook')
    await act(async () => field('Enable webhook').click())
    await press('Switch off webhook')
    expect(sent('cron::schedules::update').at(-1)?.webhook).toBeNull()
    expect(sent('secrets::set')).toHaveLength(1)
  })

  it('leaves the old generation and settings alone if the vault refuses the new key', async () => {
    schedules = [row('a', { webhook })]
    refuse['secrets::set'] = { message: 'unavailable' }
    await render()
    await press('Webhook')
    await press('New key')
    await type('Signature', 'plain')
    await press('Save webhook')
    expect(sent('secrets::set')).toHaveLength(1)
    expect(sent('secrets::set')[0]?.name).not.toBe(`CRON_WEBHOOK_a_${webhook.generation}`)
    expect(sent('cron::schedules::update')).toEqual([])
    expect(view.textContent).not.toContain('shown once')
  })

  it('shows the field cron refused and preserves the key when saving only filters', async () => {
    schedules = [row('a', { webhook })]
    refuse['cron::schedules::update'] = { code: 'INVALID_WEBHOOK', message: 'Check webhook.filters[0].path.' }
    await render()
    await press('Webhook')
    await press('Add filter')
    await type('Field 1', 'event')
    await press('Save webhook')
    expect(sent('secrets::set')).toEqual([])
    expect(view.textContent).toContain('webhook.filters[0].path')
  })
})
