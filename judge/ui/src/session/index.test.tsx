// @vitest-environment jsdom

import type { WorkerConfigurationPanelProps } from '@iii-dev/console-ui'
import type React from 'react'
import { act, type ReactNode, useEffect, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { type Engine, REMOVE_GIVE_UP_MS, removeWorker } from './engine'
import { forgetDefault, JudgeSessionPicker, SESSION_PROVIDER_KEY } from './index'

// The console provides these via its import map; the menu opens on mount,
// and a hidden control asks it to close the way an outside click would.
vi.mock('@iii-dev/console-ui', () => ({
  DropdownMenu: ({ children, onOpenChange }: { children: ReactNode; onOpenChange?(open: boolean): void }) => {
    // biome-ignore lint/correctness/useExhaustiveDependencies: mount-only open
    useEffect(() => onOpenChange?.(true), [])
    return (
      <div>
        <button type="button" data-close-menu onClick={() => onOpenChange?.(false)} />
        <button type="button" data-open-menu onClick={() => onOpenChange?.(true)} />
        {children}
      </div>
    )
  },
  DropdownMenuTrigger: ({ children, ...props }: { children: ReactNode }) => <button {...props}>{children}</button>,
  DropdownMenuContent: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  Button: ({ children, variant: _v, size: _s, ...props }: { children: ReactNode; variant?: string; size?: string }) => (
    <button type="button" {...props}>
      {children}
    </button>
  ),
  Switch: ({ onChange, ...props }: React.InputHTMLAttributes<HTMLInputElement>) => (
    <input type="checkbox" {...props} onChange={onChange} />
  ),
  IconButton: ({
    children,
    label,
    tooltip,
    tooltipSide: _s,
    variant: _v,
    ...props
  }: {
    children: ReactNode
    label: string
    tooltip?: ReactNode | false
    tooltipSide?: string
    variant?: string
  }) => (
    <>
      <button type="button" aria-label={label} {...props}>
        {children}
      </button>
      {tooltip ? <div role="tooltip">{tooltip}</div> : null}
    </>
  ),
  Skeleton: () => <span data-skeleton />,
  // The console's alert dialog: Remove awaits onConfirm, then closes; a
  // rejection stays open with its message.
  ConfirmDialog: ({
    open,
    title,
    description,
    confirmLabel,
    onConfirm,
    onOpenChange,
  }: {
    open: boolean
    title: string
    description?: ReactNode
    confirmLabel?: string
    onConfirm(): void | Promise<void>
    onOpenChange(open: boolean): void
  }) => {
    const [error, setError] = useState<string | null>(null)
    return open ? (
      <div role="alertdialog" aria-label={title}>
        <p>{description}</p>
        {error ? <p role="alert">{error}</p> : null}
        <button type="button" onClick={() => onOpenChange(false)}>
          Cancel
        </button>
        <button
          type="button"
          data-confirm
          onClick={async () => {
            try {
              await onConfirm()
              onOpenChange(false)
            } catch (caught) {
              setError(caught instanceof Error ? caught.message : String(caught))
            }
          }}
        >
          {confirmLabel}
        </button>
      </div>
    ) : null
  },
  uiClasses: { spin: 'spin', motionPickerPage: 'picker-page' },
  StatusBar: ({ children }: { children: ReactNode }) => <footer>{children}</footer>,
  WorkerConfigurationDialog: ({ configurationId }: { configurationId: string | null }) =>
    configurationId ? <output data-settings-dialog={configurationId} /> : null,
}))

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

let root: Root | null = null
let host: HTMLElement | null = null
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
  act(() => root?.unmount())
  host?.remove()
  root = null
  host = null
  forgetDefault()
})

const MODELS: Record<string, string> = {
  'judge-typesafe': 'jev-latest',
  'judge-semif': 'qwen3.5-4b',
  'judge-decider': 'decider-4b-v2',
}

function engine(registered = ['typesafe', 'semif']) {
  const state = {
    registered: [...registered],
    models: { ...MODELS },
    /** `judge-<provider>::status` replies; a provider absent here registers none. */
    status: {} as Record<string, unknown>,
    addReply: { status: 'accepted' } as unknown,
    operation: { status: 'running' } as unknown,
    /** A worker's configuration entry when it is not named after the worker (`III_CONFIG_NAME`). */
    configurationIds: {} as Record<string, string>,
    /** Whether Codex serves models through the router (it is signed in). */
    codex: false,
  }
  const entryOf = (worker: string) => state.configurationIds[worker] ?? worker
  const call = vi.fn(async (id: string, payload?: Record<string, unknown>) => {
    if (id === 'engine::functions::list') {
      // The daemon's functions are registered (the picker checks before an
      // add or a removal); `prefix` narrows the answer as the engine does.
      const prefix = typeof payload?.prefix === 'string' ? payload.prefix : ''
      return {
        functions: [
          ...['compose::add', 'compose::remove', 'compose::operation'].map((function_id) => ({
            function_id,
            worker_name: 'compose',
          })),
          ...state.registered.flatMap((p) => [
            { function_id: `judge-${p}::evaluate`, worker_name: `judge-${p}` },
            ...(p in state.status ? [{ function_id: `judge-${p}::status`, worker_name: `judge-${p}` }] : []),
          ]),
        ].filter((row) => row.function_id.startsWith(prefix)),
      }
    }
    const identity = /^(judge(?:-[a-z0-9-]+)?)::configuration-id$/.exec(id)
    if (identity) return { id: entryOf(identity[1]) }
    const status = /^judge-([a-z0-9-]+)::status$/.exec(id)
    if (status) return state.status[status[1]]
    if (id === 'configuration::get') {
      return payload?.id === entryOf('judge')
        ? { value: { provider: 'typesafe' } }
        : { value: { model: state.models[String(payload?.id)] } }
    }
    if (id === 'compose::add') {
      if (state.addReply instanceof Error) throw state.addReply
      // The daemon runs it under the caller's id.
      return state.addReply &&
        typeof state.addReply === 'object' &&
        (state.addReply as { status?: string }).status === 'accepted'
        ? { ...state.addReply, operation_id: payload?.operation_id }
        : state.addReply
    }
    if (id === 'compose::remove') {
      // Compose stops the worker: its functions leave the engine.
      const worker = String((payload?.workers as string[] | undefined)?.[0] ?? '')
      state.registered = state.registered.filter((provider) => `judge-${provider}` !== worker)
      return { status: 'accepted', operation_id: payload?.operation_id }
    }
    if (id === 'compose::operation') return state.operation
    if (id === 'router::models::list') return { models: state.codex ? [{ id: 'gpt-codex' }] : [] }
    return {}
  })
  // The bus: handlers the page registers and the observers that route to them.
  const handlers = new Map<string, (payload: unknown) => void>()
  const observers: Observer[] = []
  /** Each disposal, with how many observers of that function were active just before it. */
  const disposals: { function_id: string; active: number }[] = []
  const on = vi.fn((id: string, handler: (payload: unknown) => void) => {
    handlers.set(id, handler)
    return () => handlers.delete(id)
  })
  const observe = vi.fn((source: string | { function_id: string; filters?: Filters }, target: string) => {
    const observer =
      typeof source === 'string'
        ? { function_id: source, filters: {}, target }
        : { function_id: source.function_id, filters: source.filters ?? {}, target }
    observers.push(observer)
    return () => {
      const at = observers.indexOf(observer)
      if (at < 0) return
      disposals.push({
        function_id: observer.function_id,
        active: observers.filter((entry) => entry.function_id === observer.function_id).length,
      })
      observers.splice(at, 1)
    }
  })
  /** A call of `functionId` with `event`: it reaches every observer whose filters match it. */
  const emit = (functionId: string, event: Record<string, unknown>) => {
    for (const observer of [...observers]) {
      if (observer.function_id !== functionId || !matches(observer.filters, event)) continue
      handlers.get(observer.target.replace(/::console-test$/, ''))?.(event)
    }
  }
  return Object.assign(
    { call, on, observe, browserId: 'console-test' },
    { state, observers, disposals, handlers, emit },
  )
}

interface Condition {
  $eq?: unknown
  $in?: unknown[]
  $prefix?: string
}
type Filters = Record<string, Condition | Filters[]>
interface Observer {
  function_id: string
  filters: Filters
  target: string
}

/**
 * The filters the page uses (`$eq`, `$in` and `$prefix` on `input.<field>`,
 * and `$or`), applied to an event source's input the way iii applies them.
 */
function matches(filters: Filters, input: Record<string, unknown>): boolean {
  return Object.entries(filters).every(([path, clause]) => {
    if (path === '$or') return (clause as Filters[]).some((alternative) => matches(alternative, input))
    const value = input[path.replace(/^input\./, '')]
    return Object.entries(clause as Condition).every(([operator, operand]) => {
      if (operator === '$eq') return value === operand
      if (operator === '$in') return (operand as unknown[]).includes(value)
      if (operator === '$prefix') return typeof value === 'string' && value.startsWith(operand as string)
      throw new Error(`the fake bus has no ${operator}`)
    })
  })
}

/** The operation id the page observes `compose::on-operation-progress` for. */
function observedOperation(iii: ReturnType<typeof engine>): string {
  const observer = iii.observers.find((entry) => entry.function_id === 'compose::on-operation-progress')
  if (!observer) throw new Error('no compose::on-operation-progress observer')
  return String((observer.filters['input.operation_id'] as Condition | undefined)?.$eq)
}

/** Compose ends the operation: its terminal event reaches the page. */
function endOperation(iii: ReturnType<typeof engine>, operationId: string) {
  iii.emit('compose::on-operation-progress', {
    operation_id: operationId,
    sequence: 9,
    phase: 'complete',
    detail: '',
    terminal: true,
  })
}

/** Past the live list's debounce. */
const settle = (ms = 350) =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, ms))
  })

/** The registry's `tag=evaluation` page: judges plus unrelated workers. */
function registry(ok = true) {
  const page = {
    workers: [
      { name: 'judge-typesafe', version: '0.2.1', description: 'TypeSafe evaluation' },
      { name: 'judge', version: '0.2.1', description: 'Provider-neutral evaluation hub' },
      { name: 'judge-decider', version: '0.1.0', description: 'decider provider for the decision worker' },
      { name: 'judge-semif', version: '0.1.0', description: 'SemIf provider for the decision worker' },
      { name: 'eval', version: '0.2.14', description: 'benchmarks' },
    ],
    pagination: { has_more: false },
  }
  return vi.fn(async (url: string) => {
    expect(url).toBe('https://api.workers.iii.dev/w?tag=evaluation')
    return ok ? new Response(JSON.stringify(page), { status: 200 }) : new Response('down', { status: 503 })
  })
}

/** The Console's inline editor, reduced to what the picker relies on. */
function FakePanel({ configurationId, onDirtyChange, onSaved }: WorkerConfigurationPanelProps) {
  return (
    <section data-panel={configurationId}>
      <button type="button" onClick={() => onDirtyChange?.(true)}>
        edit
      </button>
      <button type="button" onClick={() => onSaved?.({})}>
        save
      </button>
    </section>
  )
}

async function mount(
  metadata: Record<string, unknown>,
  {
    iii = engine(),
    setMetadata = vi.fn<(patch: Record<string, unknown>) => void>(),
    panel = FakePanel as typeof FakePanel | null,
    reportAtDefault,
  }: {
    iii?: ReturnType<typeof engine>
    setMetadata?: ReturnType<typeof vi.fn<(patch: Record<string, unknown>) => void>>
    panel?: typeof FakePanel | null
    reportAtDefault?: (atDefault: boolean) => void
  } = {},
) {
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () => {
    root!.render(
      <JudgeSessionPicker
        iii={iii as unknown as Engine}
        configurationPanel={panel ?? undefined}
        sessionId="s1"
        isStreaming={false}
        metadata={metadata}
        setMetadata={setMetadata}
        reportAtDefault={reportAtDefault}
      />,
    )
  })
  // Let the listing (functions, then each judge's settings) settle.
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
  const view = host
  const option = (id: string) => view.querySelector<HTMLButtonElement>(`[data-judge-option="${id}"]`)
  const options = () =>
    [...view.querySelectorAll<HTMLElement>('[data-judge-option]')].map((row) => row.dataset.judgeOption)
  const labels = () =>
    [...view.querySelectorAll('[data-judge-option] .judge-ui-session-option-label')].map((label) => label.textContent)
  // On the page on screen first: every page stays mounted, the others inert.
  const button = (name: string) => {
    const scopes = [view.querySelector('[data-page][data-active="true"]'), view]
    const found = scopes
      .flatMap((scope) => [...(scope?.querySelectorAll<HTMLButtonElement>('button') ?? [])])
      .find((candidate) => (candidate.getAttribute('aria-label') ?? candidate.textContent?.trim()) === name)
    if (!found) throw new Error(`no button ${name}: ${view.textContent}`)
    return found
  }
  const activePage = () => view.querySelector<HTMLElement>('[data-page][data-active="true"]')?.dataset.page
  return { view, iii, setMetadata, option, options, labels, button, activePage }
}

async function type(input: HTMLInputElement, text: string) {
  await act(async () => {
    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!
    setValue.call(input, text)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

async function press(input: HTMLInputElement, key: string) {
  await act(async () => {
    input.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }))
  })
}

describe('per-session decision model provider', () => {
  it("lists the default decision model first with its designation, then Off and each other running decision model with its model, and writes only this session's metadata key", async () => {
    const { view, iii, setMetadata, option, options, labels } = await mount({
      [SESSION_PROVIDER_KEY]: 'typesafe',
      model: 'm',
    })
    expect(view.querySelector('.judge-ui-session-trigger')?.textContent).toBe('Jev')
    // The settings' judge is one row carrying "Default", never a second entry.
    expect(options()).toEqual(['typesafe', 'semif'])
    expect(labels()).toEqual(['Jev', 'SemIf'])
    expect(option('semif')?.textContent).toContain('qwen3.5-4b')
    expect(option('typesafe')?.textContent).toContain('jev-latest')
    expect(option('typesafe')?.querySelector('.judge-ui-session-option-description')?.textContent).toBe(
      'Default · jev-latest',
    )
    expect(option('semif')?.querySelector('.judge-ui-session-option-description')?.textContent).toBe('qwen3.5-4b')
    expect(option('typesafe')?.getAttribute('aria-pressed')).toBe('true')
    // A judge's model comes from its settings, read raw: no `${VAR}` expands into the page.
    expect(iii.call).toHaveBeenCalledWith('configuration::get', { id: 'judge-semif', raw: true }, { timeoutMs: 5_000 })
    expect(iii.call.mock.calls.some(([id]) => id === 'judge::models::list')).toBe(false)
    await act(async () => option('semif')!.click())
    expect(setMetadata).toHaveBeenLastCalledWith({ [SESSION_PROVIDER_KEY]: 'semif' })
    // Picking a provider starts its model load before the session's next turn.
    expect(iii.call).toHaveBeenCalledWith(
      'judge::models::list',
      { provider: 'semif', timeout_ms: 1_000 },
      { timeoutMs: 10_000 },
    )
    // Choosing the default judge writes nothing: the session follows the
    // judge settings from here on.
    const calls = iii.call.mock.calls.length
    await act(async () => option('typesafe')!.click())
    expect(setMetadata).toHaveBeenLastCalledWith({ [SESSION_PROVIDER_KEY]: undefined })
    expect(iii.call.mock.calls.length).toBe(calls)
  })

  // Default resolves to the judge settings' provider, so it is not "no
  // judge"; Off is, and the hub answers it without forwarding.
  it('turns the decision model off for this session with the switch, and back to Default', async () => {
    const { view, iii, setMetadata } = await mount({})
    expect(view.querySelector('.judge-ui-session-trigger')?.textContent).toBe('Jev')
    const toggle = view.querySelector<HTMLInputElement>('input[aria-label="Decision model for this chat"]')!
    expect(toggle.checked).toBe(true)
    const calls = iii.call.mock.calls.length
    await act(async () => toggle.click())
    expect(setMetadata).toHaveBeenLastCalledWith({ [SESSION_PROVIDER_KEY]: 'off' })
    // Nothing to warm up: no judge will be asked.
    expect(iii.call.mock.calls.length).toBe(calls)
  })

  it('shows an off session as having no decision model, without a warning', async () => {
    const { view, options } = await mount({ [SESSION_PROVIDER_KEY]: 'off' })
    const menuButton = view.querySelector('.judge-ui-session-trigger')
    expect(menuButton?.textContent).toBe('No decision model')
    expect(menuButton?.hasAttribute('data-warning')).toBe(false)
    const toggle = view.querySelector<HTMLInputElement>('input[aria-label="Decision model for this chat"]')!
    expect(toggle.checked).toBe(false)
    expect(view.textContent).toContain('Off: the agent decides on its own')
    // `off` is not a provider: it never shows up as a row, and the rows dim.
    expect(options()).not.toContain('off')
    expect(view.querySelector('.judge-ui-session-options')?.hasAttribute('data-off')).toBe(true)
  })

  it.each([
    ['follows the default', {}, () => {}, true],
    ['chose a decision model', { [SESSION_PROVIDER_KEY]: 'semif' }, () => {}, false],
    ['turned it off', { [SESSION_PROVIDER_KEY]: 'off' }, () => {}, false],
    [
      'follows a default that is not configured',
      {},
      (iii: ReturnType<typeof engine>) => {
        iii.state.status.typesafe = { configured: false }
      },
      false,
    ],
    [
      'cannot read the list',
      {},
      (iii: ReturnType<typeof engine>) => {
        iii.call.mockRejectedValue(new Error('engine is down'))
      },
      false,
    ],
    [
      'cannot read which judge is the default',
      {},
      (iii: ReturnType<typeof engine>) => {
        const answer = iii.call.getMockImplementation()!
        iii.call.mockImplementation(async (id, payload) => {
          if (id === 'configuration::get') throw new Error('no such entry')
          return answer(id, payload)
        })
      },
      false,
    ],
  ] as const)(
    'tells the composer whether there is something to see: a chat that %s',
    async (_, metadata, set, atDefault) => {
      const iii = engine()
      set(iii)
      const reportAtDefault = vi.fn()
      const { view } = await mount(metadata, { iii, reportAtDefault })
      await act(async () => view.querySelector<HTMLButtonElement>('[data-close-menu]')!.click())
      await settle()
      expect(reportAtDefault).toHaveBeenLastCalledWith(atDefault)
    },
  )

  it('starts the next chat with what was wrong in the last', async () => {
    const iii = engine()
    iii.state.status.typesafe = { configured: false }
    await mount({}, { iii })
    await settle()
    act(() => root?.unmount())
    host?.remove()
    const reportAtDefault = vi.fn()
    await mount({}, { iii, reportAtDefault })
    expect(reportAtDefault).toHaveBeenCalled()
    expect(reportAtDefault).not.toHaveBeenCalledWith(true)
  })

  it('leaves the composer as it is while its menu is open', async () => {
    const iii = engine()
    iii.state.status.typesafe = { configured: false }
    const reportAtDefault = vi.fn()
    const { view } = await mount({}, { iii, reportAtDefault })
    await settle()
    // The menu opened before the list was read: the warning waits.
    expect(view.querySelector('.judge-ui-session-trigger')?.hasAttribute('data-warning')).toBe(true)
    expect(reportAtDefault).not.toHaveBeenCalledWith(false)
    await act(async () => view.querySelector<HTMLButtonElement>('[data-close-menu]')!.click())
    expect(reportAtDefault).toHaveBeenLastCalledWith(false)
  })

  it('keeps a stored provider that is not running selectable', async () => {
    const { option, view } = await mount({ [SESSION_PROVIDER_KEY]: 'laya' })
    expect(option('laya')?.textContent).toContain('Not running')
    expect(option('laya')?.hasAttribute('data-warning')).toBe(true)
    const menuButton = view.querySelector('.judge-ui-session-trigger')
    expect(menuButton?.hasAttribute('data-warning')).toBe(true)
    expect(menuButton?.getAttribute('title')).toBe('Laya is not running')
    expect(option('laya')?.getAttribute('aria-pressed')).toBe('true')
    // Nothing answers for its settings, so there is nothing to configure.
    expect(view.querySelector('button[aria-label="Configure laya"]')).toBeNull()
  })

  it('filters the decision models, moves with the arrows and picks on Enter', async () => {
    // The filter only shows once there are enough judges to need one.
    const { view, setMetadata, options } = await mount(
      {},
      { iii: engine(['typesafe', 'semif', 'laya', 'decider', 'clef', 'openai']) },
    )
    const filter = view.querySelector<HTMLInputElement>('input[aria-label="Filter decision models"]')!
    // The highlight starts on the session's choice (the default judge) and
    // walks down, past Off.
    expect(view.querySelector('[data-highlighted]')?.getAttribute('data-judge-option')).toBe('typesafe')
    await press(filter, 'ArrowDown')
    expect(view.querySelector('[data-highlighted]')?.getAttribute('data-judge-option')).toBe('clef')
    expect(filter.getAttribute('aria-activedescendant')).toBe(view.querySelector('[data-highlighted]')?.id)
    // The field controls a listbox of options; the choice is aria-selected.
    const listbox = view.querySelector(`#${CSS.escape(filter.getAttribute('aria-controls') ?? '')}`)
    expect(listbox?.getAttribute('role')).toBe('listbox')
    const optionRows = [...(listbox?.querySelectorAll('[data-judge-option]') ?? [])]
    expect(optionRows.every((row) => row.getAttribute('role') === 'option')).toBe(true)
    expect(listbox?.querySelector('[data-judge-option="typesafe"]')?.getAttribute('aria-selected')).toBe('true')
    expect(listbox?.querySelector('[data-judge-option="clef"]')?.getAttribute('aria-selected')).toBe('false')
    await press(filter, 'Enter')
    expect(setMetadata).toHaveBeenLastCalledWith({ [SESSION_PROVIDER_KEY]: 'clef' })
    // The default judge matches on its model too, and picking it writes
    // nothing: the session follows the settings.
    await type(filter, 'jev')
    expect(options()).toEqual(['typesafe'])
    await press(filter, 'Enter')
    expect(setMetadata).toHaveBeenLastCalledWith({ [SESSION_PROVIDER_KEY]: undefined })
    await type(filter, 'nothing')
    expect(options()).toEqual([])
    expect(view.textContent).toContain('No decision model matches “nothing”.')
    // The list keeps the height it had when filtering began (here the floor:
    // jsdom lays nothing out), so the menu does not shrink around the matches.
    const list = view.querySelector<HTMLElement>('.judge-ui-session-list')!
    expect(list.style.height).toBe('200px')
    await type(filter, '')
    expect(list.style.height).toBe('')
  })

  it('a decision model named "default" gets its own row, apart from the default decision model', async () => {
    const { view, options } = await mount({}, { iii: engine(['default', 'typesafe']) })
    const ids = [...view.querySelectorAll('[data-judge-option]')].map((row) => row.id)
    expect(new Set(ids).size).toBe(ids.length)
    expect(options()).toEqual(['typesafe', 'default'])
  })

  it('configures a decision model inside the picker and comes back to the list', async () => {
    const { view, button, activePage } = await mount({})
    expect(activePage()).toBe('judges')
    await act(async () => button('Configure Jev').click())
    expect(activePage()).toBe('configure')
    expect(view.querySelector('[data-page="configure"] h2')?.textContent).toBe('Jev')
    expect(view.querySelector('[data-panel]')?.getAttribute('data-panel')).toBe('judge-typesafe')
    await act(async () => button('Back to decision models').click())
    expect(activePage()).toBe('judges')
    await act(async () => button('Decision model settings').click())
    expect(view.querySelector('[data-page="configure"] h2')?.textContent).toBe('Decision model settings')
    expect(view.querySelector('[data-panel]')?.getAttribute('data-panel')).toBe('judge')
  })

  it('asks before leaving settings with unsaved edits', async () => {
    const { view, button, activePage } = await mount({})
    await act(async () => button('Configure Jev').click())
    await act(async () => button('edit').click())
    await act(async () => button('Back to decision models').click())
    expect(activePage()).toBe('configure')
    expect(view.querySelector('[role="alert"]')?.textContent).toContain('Discard the changes you have not saved?')
    await act(async () => button('Keep editing').click())
    expect(view.querySelector('[role="alert"]')).toBeNull()
    // Closing the menu asks too, and keeps it open until answered.
    await act(async () => view.querySelector<HTMLElement>('[data-close-menu]')!.click())
    expect(activePage()).toBe('configure')
    await act(async () => button('Discard').click())
    expect(activePage()).toBe('judges')
  })

  it('reads the decision models again after a save, so a new model shows', async () => {
    const iii = engine()
    const { button, option } = await mount({}, { iii })
    await act(async () => button('Configure SemIf').click())
    iii.state.models['judge-semif'] = 'qwen3.5-9b'
    await act(async () => button('save').click())
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect(option('semif')?.textContent).toContain('qwen3.5-9b')
  })

  it('opens the settings in Settings on a Console without the inline editor', async () => {
    const { view, button, activePage } = await mount({}, { panel: null })
    await act(async () => button('Decision model settings').click())
    expect(activePage()).toBe('judges')
    expect(view.querySelector('[data-settings-dialog]')?.getAttribute('data-settings-dialog')).toBe('judge')
  })

  it('adds a registry decision model that is not installed, follows it until it registers, then offers its settings', async () => {
    vi.stubGlobal('fetch', registry())
    const iii = engine()
    // Accepted, then still running when the judge registers.
    iii.state.addReply = { status: 'accepted', operation_id: 'op-2', requested: 1 }
    const { view, button, option, options, activePage } = await mount({}, { iii })
    await act(async () => button('Add a decision model').click())
    await act(async () => {})
    expect(activePage()).toBe('add')
    // Installed judges and the hub itself stay off the page.
    const rows = () =>
      [...view.querySelectorAll('.judge-ui-session-add-title [data-label]')].map((row) => row.textContent)
    expect(rows()).toEqual(['Decider'])
    // The page's first focus (its back button, again on the next frame) lands first.
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50))
    })
    expect(document.activeElement).toBe(button('Back to decision models'))
    await act(async () => button('Add Decider').click())
    // Its button gives way to a status: focus waits on the row, not the
    // last button on the page.
    const row = view.querySelector<HTMLElement>('[data-judge-row="judge-decider"]')
    expect(document.activeElement).toBe(row)
    const operationId = observedOperation(iii)
    expect(operationId).toMatch(/^compose:[0-9a-f-]{36}$/)
    // Observed terminal-only, before the add, under the id the add then names.
    expect(iii.observe).toHaveBeenLastCalledWith(
      {
        function_id: 'compose::on-operation-progress',
        filters: { 'input.operation_id': { $eq: operationId }, 'input.terminal': { $eq: true } },
      },
      expect.stringMatching(/^iii::judge-ui::operation-progress::\d+::console-test$/),
    )
    const observed = iii.observe.mock.invocationCallOrder.at(-1)!
    const added = iii.call.mock.calls.findIndex(([id]) => id === 'compose::add')
    expect(iii.call.mock.invocationCallOrder[added]).toBeGreaterThan(observed)
    expect(iii.call).toHaveBeenCalledWith(
      'compose::add',
      { workers: ['judge-decider'], operation_id: operationId },
      { timeoutMs: 600_000 },
    )
    expect(view.textContent).toContain('Adding')
    // The judge registering is an engine event, not something polled for.
    iii.state.registered.push('decider')
    await act(async () => iii.emit('engine::on-functions-changed', { event: 'functions_changed', functions: [] }))
    await settle()
    // Registered: focus moves on to the row's next step.
    const configureButton = button('Configure')
    expect(document.activeElement).toBe(configureButton)
    await act(async () => configureButton.click())
    expect(activePage()).toBe('configure')
    expect(view.querySelector('[data-panel]')?.getAttribute('data-panel')).toBe('judge-decider')
    // Back goes to the page that opened the settings, onto the same button.
    await act(async () => button('Back to Add a decision model').click())
    expect(activePage()).toBe('add')
    expect(document.activeElement).toBe(configureButton)
    // Back on the list, focus lands on the decision model just added.
    await act(async () => button('Back to decision models').click())
    expect(activePage()).toBe('judges')
    expect(options()).toEqual(['typesafe', 'decider', 'semif'])
    expect(document.activeElement).toBe(option('decider'))
  }, 10_000)

  it('never dispatches a removal after its deadline passed', async () => {
    // compose::remove is not registered; the picker waits for it. The
    // removal gives up first: a registration after that must not remove.
    const iii = engine(['laya'])
    iii.state.registered = ['laya']
    const original = iii.call.getMockImplementation()!
    let composeListed = false
    iii.call.mockImplementation(async (id: string, payload?: Record<string, unknown>) => {
      if (
        id === 'engine::functions::list' &&
        typeof payload?.prefix === 'string' &&
        payload.prefix.startsWith('compose::')
      ) {
        return { functions: composeListed ? [{ function_id: payload.prefix, worker_name: 'compose' }] : [] }
      }
      return original(id, payload)
    })
    vi.useFakeTimers()
    try {
      const outcome = removeWorker(iii as unknown as Engine, 'judge-laya').then(
        () => 'resolved',
        (error: Error) => error.message,
      )
      await vi.advanceTimersByTimeAsync(REMOVE_GIVE_UP_MS + 1_000)
      await expect(outcome).resolves.toContain('did not finish')
      // Compose registers late: the wait is over, nothing is dispatched.
      composeListed = true
      for (const [handlerId, handler] of iii.handlers) {
        if (handlerId.includes('functions')) handler({ event: 'functions_changed' })
      }
      await vi.advanceTimersByTimeAsync(5_000)
      expect(iii.call.mock.calls.filter(([id]) => id === 'compose::remove')).toHaveLength(0)
    } finally {
      vi.useRealTimers()
    }
  })

  it('shows why an add failed and offers a retry', async () => {
    vi.stubGlobal('fetch', registry())
    const iii = engine()
    iii.state.addReply = { status: 'failed', error: { message: 'worker judge-decider not found' } }
    const { view, button } = await mount({}, { iii })
    await act(async () => button('Add a decision model').click())
    await act(async () => {})
    await act(async () => button('Add Decider').click())
    await act(async () => {})
    expect(view.querySelector('[role="alert"]')?.textContent).toBe('worker judge-decider not found')
    expect(view.querySelector('button[aria-label="Retry adding Decider"]')).not.toBeNull()
  })

  it('shows why the compose operation failed after it was accepted', async () => {
    vi.stubGlobal('fetch', registry())
    const iii = engine()
    const reason = "Worker 'judge-decider' does not support platform 'x86_64-unknown-linux-musl'."
    // The daemon's detail, verbatim: the reason sits between resolver noise
    // and advice for the publisher.
    const detail = `container 'judge-decider': no version of 'judge-decider' satisfies '*'. ${reason} Publish a 'judge-decider' binary for 'x86_64-unknown-linux-musl' or install on a supported platform. (available: x86_64-unknown-linux-gnu)`
    iii.state.addReply = { status: 'accepted', requested: 1 }
    const { view, button } = await mount({}, { iii })
    await act(async () => button('Add a decision model').click())
    await act(async () => {})
    await act(async () => button('Add Decider').click())
    await act(async () => {})
    const operationId = observedOperation(iii)
    // The one catch-up read finds it still running: nothing more is read
    // until compose says it ended.
    expect(iii.call).toHaveBeenCalledWith('compose::operation', { operation_id: operationId }, { timeoutMs: 5_000 })
    const reads = () => iii.call.mock.calls.filter(([id]) => id === 'compose::operation').length
    expect(reads()).toBe(1)
    expect(view.textContent).toContain('Adding')
    iii.state.operation = { status: 'failed', last_event: { terminal: true, detail } }
    await act(async () => endOperation(iii, operationId))
    await act(async () => {})
    expect(reads()).toBe(2)
    expect(view.querySelector('[role="alert"]')?.textContent).toBe(reason)
    expect(view.querySelector('button[aria-label="Retry adding Decider"]')).not.toBeNull()
    // Settled: the observer is gone.
    expect(iii.observers.some((entry) => entry.function_id === 'compose::on-operation-progress')).toBe(false)
  })

  it('settles from the catch-up read an operation that ended before its observer was active', async () => {
    vi.stubGlobal('fetch', registry())
    const iii = engine()
    iii.state.addReply = { status: 'accepted', requested: 1 }
    iii.state.operation = { status: 'cancelled', last_event: { terminal: true, detail: 'operation cancelled' } }
    const { view, button } = await mount({}, { iii })
    await act(async () => button('Add a decision model').click())
    await act(async () => {})
    await act(async () => button('Add Decider').click())
    await act(async () => {})
    expect(view.querySelector('[role="alert"]')?.textContent).toBe('The add was cancelled.')
    expect(iii.observers.some((entry) => entry.function_id === 'compose::on-operation-progress')).toBe(false)
  })

  it('reports an add that compose calls done but whose decision model never starts', async () => {
    vi.stubGlobal('fetch', registry())
    const iii = engine()
    // A worker that is not required and failed to start, or one declared and
    // stopped, still ends the operation as succeeded.
    iii.state.addReply = { status: 'accepted', requested: 1 }
    const { view, button } = await mount({}, { iii })
    vi.useFakeTimers()
    await act(async () => button('Add a decision model').click())
    await act(async () => {})
    await act(async () => button('Add Decider').click())
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0)
    })
    const operationId = observedOperation(iii)
    iii.state.operation = {
      status: 'succeeded',
      last_event: { terminal: true, detail: 'all requested workers are ready' },
    }
    await act(async () => endOperation(iii, operationId))
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3_100)
    })
    expect(view.textContent).toContain('Adding')
    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_100)
    })
    expect(view.querySelector('[role="alert"]')?.textContent).toBe(
      'judge-decider was added but has not started; check its logs in Settings → Workers.',
    )
    // It starts late: the engine says so, and the open picker settles it.
    iii.state.registered.push('decider')
    await act(async () => iii.emit('engine::on-functions-changed', { event: 'functions_changed', functions: [] }))
    await act(async () => {
      await vi.advanceTimersByTimeAsync(400)
    })
    expect(view.querySelector('[data-page="add"] .judge-ui-session-add-row button')?.textContent).toBe('Configure')
  })

  it('never reads the decision models on a timer, only on engine changes while the picker is mounted', async () => {
    const iii = engine()
    const { view, option } = await mount({}, { iii })
    vi.useFakeTimers()
    const lists = () =>
      iii.call.mock.calls.filter(([id, payload]) => id === 'engine::functions::list' && !payload?.prefix).length
    const before = lists()
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000)
    })
    expect(lists()).toBe(before)
    // The configuration observer selects the entries the picker reads by id:
    // another worker's entry never reaches it.
    expect(iii.observers.find((entry) => entry.function_id === 'configuration::on-updated')?.filters).toEqual({
      $or: [{ 'input.id': { $in: ['judge', 'judge-semif', 'judge-typesafe'] } }, { 'input.id': { $prefix: 'judge-' } }],
    })
    await act(async () =>
      iii.emit('configuration::on-updated', {
        type: 'configuration',
        event_type: 'configuration:updated',
        id: 'llm-router',
      }),
    )
    await act(async () => {
      await vi.advanceTimersByTimeAsync(400)
    })
    expect(lists()).toBe(before)
    // A judge's settings changing is: a burst reads once.
    iii.state.models['judge-semif'] = 'qwen3.5-9b'
    await act(async () => {
      iii.emit('configuration::on-updated', {
        type: 'configuration',
        event_type: 'configuration:updated',
        id: 'judge-semif',
      })
      iii.emit('configuration::on-updated', {
        type: 'configuration',
        event_type: 'configuration:updated',
        id: 'judge-semif',
      })
    })
    await act(async () => {
      await vi.advanceTimersByTimeAsync(400)
    })
    expect(lists()).toBe(before + 1)
    expect(option('semif')?.textContent).toContain('qwen3.5-9b')
    // Closing the menu keeps them: the menu button's warning follows the engine.
    await act(async () => view.querySelector<HTMLElement>('[data-close-menu]')!.click())
    expect(iii.observers.map((entry) => entry.function_id).sort()).toEqual([
      'configuration::on-updated',
      'engine::on-functions-changed',
      'secrets::on-changed',
    ])
    // Unmounting drops them.
    act(() => root?.unmount())
    root = null
    expect(iii.observers).toEqual([])
  })

  it('observes the configuration entries of decision models listed under other names, the new observer before the old is gone', async () => {
    const iii = engine()
    iii.state.configurationIds = { judge: 'judge-hub-prod', 'judge-semif': 'semif-prod' }
    iii.state.models['semif-prod'] = 'qwen3.5-4b'
    const { option } = await mount({}, { iii })
    const configurationObservers = () =>
      iii.observers.filter((entry) => entry.function_id === 'configuration::on-updated')
    expect(configurationObservers()).toHaveLength(1)
    expect(configurationObservers()[0].filters).toEqual({
      $or: [
        { 'input.id': { $in: ['judge', 'judge-hub-prod', 'judge-typesafe', 'semif-prod'] } },
        { 'input.id': { $prefix: 'judge-' } },
      ],
    })
    // Each change of the set (the hub's id read, the judges listed) is
    // observed first; the observer it replaces is disposed after.
    const observed = iii.observe.mock.calls.filter(
      ([source]) => typeof source === 'object' && source.function_id === 'configuration::on-updated',
    )
    expect(observed.length).toBeGreaterThan(1)
    const replaced = iii.disposals.filter((entry) => entry.function_id === 'configuration::on-updated')
    expect(replaced).toHaveLength(observed.length - 1)
    expect(replaced.every((entry) => entry.active === 2)).toBe(true)
    // One handler throughout.
    expect(new Set(observed.map(([, target]) => target)).size).toBe(1)
    // An entry named after no judge is news when a listed judge reads it.
    vi.useFakeTimers()
    const lists = () =>
      iii.call.mock.calls.filter(([id, payload]) => id === 'engine::functions::list' && !payload?.prefix).length
    const before = lists()
    iii.state.models['semif-prod'] = 'qwen3.5-9b'
    await act(async () =>
      iii.emit('configuration::on-updated', {
        type: 'configuration',
        event_type: 'configuration:updated',
        id: 'semif-prod',
      }),
    )
    await act(async () => {
      await vi.advanceTimersByTimeAsync(400)
    })
    expect(lists()).toBe(before + 1)
    expect(option('semif')?.textContent).toContain('qwen3.5-9b')
    act(() => root?.unmount())
    root = null
    expect(iii.observers).toEqual([])
  })

  it('warns on the menu button and in the list when the chosen decision model has no usable key, until it has one', async () => {
    const iii = engine()
    const reason =
      'no API key: save one in the judge-typesafe settings, or export TYPESAFE_API_KEY in its process and restart it'
    iii.state.status.typesafe = { configured: false, reason }
    const { view, option } = await mount({ [SESSION_PROVIDER_KEY]: 'typesafe' }, { iii })
    const menuButton = () => view.querySelector('.judge-ui-session-trigger')
    expect(menuButton()?.textContent).toBe('Jev')
    expect(menuButton()?.hasAttribute('data-warning')).toBe(true)
    expect(menuButton()?.getAttribute('aria-label')).toBe(
      `Decision model for this session: Jev. Jev is not configured: ${reason}`,
    )
    expect(option('typesafe')?.textContent).toContain('Needs an API key')
    expect(option('typesafe')?.getAttribute('title')).toBe(`Not configured: ${reason}`)
    expect(option('typesafe')?.hasAttribute('data-warning')).toBe(true)
    // The same row carries the Default designation: no second entry to warn.
    expect(option('typesafe')?.querySelector('.judge-ui-session-option-description')?.textContent).toBe(
      'Default · Needs an API key',
    )
    expect(view.querySelectorAll('[data-warning][data-judge-option]').length).toBe(1)
    // A local judge registers no status and is never asked for one.
    expect(option('semif')?.hasAttribute('data-warning')).toBe(false)
    expect(iii.call.mock.calls.some(([id]) => id === 'judge-semif::status')).toBe(false)
    // The key lands as a secret while the menu is closed: the menu button clears.
    await act(async () => view.querySelector<HTMLElement>('[data-close-menu]')!.click())
    iii.state.status.typesafe = { configured: true }
    await act(async () => iii.emit('secrets::on-changed', { name: 'TYPESAFE_API_KEY' }))
    await settle()
    expect(menuButton()?.hasAttribute('data-warning')).toBe(false)
    expect(menuButton()?.getAttribute('title')).toBe('Decision model for this session: Jev')
  })

  it('warns when the default decision model has no usable key', async () => {
    const iii = engine()
    iii.state.status.typesafe = { configured: false }
    const { view, option } = await mount({}, { iii })
    expect(view.querySelector('.judge-ui-session-trigger')?.getAttribute('title')).toBe(
      'Jev is not configured: no usable key',
    )
    expect(option('typesafe')?.textContent).toContain('Not configured')
    expect(option('typesafe')?.hasAttribute('data-warning')).toBe(true)
  })

  it('says so when the registry is unreachable', async () => {
    vi.stubGlobal('fetch', registry(false))
    const { view, button } = await mount({})
    await act(async () => button('Add a decision model').click())
    await act(async () => {})
    expect(view.textContent).toContain('The workers registry is unreachable right now.')
  })

  it('explains the decision model and where this session uses it beside the picker', async () => {
    const { view } = await mount({})
    expect(view.querySelector('button[aria-label="What is the decision model?"]')).not.toBeNull()
    const help = [...view.querySelectorAll('[role="tooltip"]')].map((tip) => tip.textContent).join(' ')
    expect(help).toContain('Picks the right function for a call')
    expect(help).toContain('Fixes a broken function call before it fails')
    expect(help).toContain('Chooses what to click on a page')
  })
  it('removes a decision model from the picker: it leaves the list, the chat follows the default, and Add a decision model offers it again', async () => {
    vi.stubGlobal('fetch', registry())
    const iii = engine(['typesafe', 'semif', 'decider'])
    iii.state.operation = { status: 'completed', last_event: { terminal: true, detail: 'removed' } }
    const { view, setMetadata, options, button } = await mount({ [SESSION_PROVIDER_KEY]: 'semif' }, { iii })
    expect(options()).toEqual(['typesafe', 'decider', 'semif'])
    // Every running judge has a Remove beside its settings.
    expect(view.querySelector('button[aria-label="Remove Jev"]')).not.toBeNull()
    await act(async () => button('Remove SemIf').click())
    const dialog = view.ownerDocument.querySelector('[role="alertdialog"]')
    expect(dialog?.getAttribute('aria-label')).toBe('Remove SemIf?')
    // The description says what happens, not the judge's name again.
    expect(dialog?.textContent).toContain('Its worker stops and leaves this project.')
    expect(iii.call.mock.calls.some(([id]) => id === 'compose::remove')).toBe(false)
    await act(async () => view.querySelector<HTMLButtonElement>('[data-confirm]')!.click())
    await settle()
    const removed = iii.call.mock.calls.find(([id]) => id === 'compose::remove')
    expect(removed?.[1]).toMatchObject({ workers: ['judge-semif'] })
    expect(view.querySelector('[role="alertdialog"]')).toBeNull()
    // The chat had chosen it, so it goes back to the default. (This fake
    // host never applies the write, so the session still names it and the
    // list keeps it as a stored choice that is not running.)
    expect(setMetadata).toHaveBeenLastCalledWith({ [SESSION_PROVIDER_KEY]: undefined })
    expect(view.querySelector('[data-judge-option="semif"]')?.textContent).toContain('Not running')
    expect(view.querySelector('button[aria-label="Remove SemIf"]')).toBeNull()
    expect(options()).toEqual(['typesafe', 'decider', 'semif'])
    // The registry page offers it again.
    await act(async () => button('Add a decision model').click())
    await settle()
    expect(button('Add SemIf')).toBeTruthy()
  })

  it('warns that removing the default decision model leaves following chats without one, and keeps a failed removal open', async () => {
    const iii = engine(['typesafe', 'semif'])
    iii.state.operation = { status: 'failed', last_event: { terminal: true, detail: 'compose file is read-only' } }
    const { view, setMetadata, options, button } = await mount({}, { iii })
    await act(async () => button('Remove Jev').click())
    const dialog = () => view.ownerDocument.querySelector('[role="alertdialog"]')
    expect(dialog()?.textContent).toContain('This decision model is the default')
    await act(async () => view.querySelector<HTMLButtonElement>('[data-confirm]')!.click())
    await settle()
    expect(dialog()?.querySelector('[role="alert"]')?.textContent).toBe('compose file is read-only')
    expect(setMetadata).not.toHaveBeenCalled()
    expect(options()).toContain('typesafe')
  })
  it('says to add a decision model, and opens on an empty state whose button adds one, when none can answer', async () => {
    vi.stubGlobal('fetch', registry())
    // What a new project starts with: the hub's hosted default, without its key.
    const iii = engine(['typesafe'])
    iii.state.status.typesafe = { configured: false, reason: 'no API key: save one in the judge-typesafe settings' }
    const { view, button, activePage } = await mount({}, { iii })
    const trigger = () => view.querySelector('.judge-ui-session-trigger')
    expect(trigger()?.textContent).toBe('Decision model')
    expect(trigger()?.getAttribute('title')).toBe('No decision model can answer yet. Add one')
    await act(async () => view.querySelector<HTMLElement>('[data-close-menu]')!.click())
    await act(async () => view.querySelector<HTMLElement>('[data-open-menu]')!.click())
    await act(async () => {})
    // The list's place is the empty state, its one button the way in.
    expect(activePage()).toBe('judges')
    expect(view.querySelector('.judge-ui-session-emptystate')?.textContent).toContain('No decision model yet')
    expect(view.querySelector<HTMLElement>('.judge-ui-session-list')?.hidden).toBe(true)
    await act(async () => view.querySelector<HTMLButtonElement>('.judge-ui-session-emptystate button')!.click())
    await act(async () => {})
    expect(activePage()).toBe('add')
    // The judge that runs without its key is on the same page, with the way to give it one.
    const rows = () =>
      [...view.querySelectorAll('.judge-ui-session-add-title [data-label]')].map((row) => row.textContent)
    expect(rows()).toEqual(['Jev', 'Decider', 'SemIf'])
    await act(async () => button('Add key').click())
    expect(activePage()).toBe('configure')
    expect(view.querySelector('[data-panel]')?.getAttribute('data-panel')).toBe('judge-typesafe')
  })

  it('keeps the list when the chat turned its decision model off, even with none answering', async () => {
    const iii = engine(['typesafe'])
    iii.state.status.typesafe = { configured: false }
    const { view, activePage } = await mount({ [SESSION_PROVIDER_KEY]: 'off' }, { iii })
    expect(view.querySelector('.judge-ui-session-trigger')?.textContent).toBe('No decision model')
    await act(async () => view.querySelector<HTMLElement>('[data-close-menu]')!.click())
    await act(async () => view.querySelector<HTMLElement>('[data-open-menu]')!.click())
    expect(activePage()).toBe('judges')
  })

  it('adds Decisions through the Codex sign-in in one tap and makes it the default', async () => {
    const page = {
      workers: [
        { name: 'judge-typesafe', version: '0.2.1', description: 'TypeSafe evaluation' },
        { name: 'judge-openai', version: '0.1.0', description: 'OpenAI Decisions' },
        { name: 'judge-semif', version: '0.1.0', description: 'SemIf provider for the decision worker' },
      ],
    }
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(JSON.stringify(page), { status: 200 })),
    )
    const iii = engine(['typesafe'])
    iii.state.status.typesafe = { configured: false }
    iii.state.codex = true
    iii.state.addReply = { status: 'accepted', operation_id: 'op-3', requested: 1 }
    const { view, button, activePage } = await mount({}, { iii })
    await act(async () => view.querySelector<HTMLElement>('[data-close-menu]')!.click())
    await act(async () => view.querySelector<HTMLElement>('[data-open-menu]')!.click())
    await act(async () => {})
    await act(async () => view.querySelector<HTMLButtonElement>('.judge-ui-session-emptystate button')!.click())
    await act(async () => {})
    expect(activePage()).toBe('add')
    // The one that needs nothing typed leads, and says what it uses.
    const rows = () =>
      [...view.querySelectorAll('.judge-ui-session-add-title [data-label]')].map((row) => row.textContent)
    expect(rows()[0]).toBe('Decisions')
    expect(view.querySelector('.judge-ui-session-add-runs')?.textContent).toBe(
      'Uses your ChatGPT plan, through your Codex sign-in',
    )
    await act(async () => button('Use Decisions with your ChatGPT plan').click())
    expect(iii.call).toHaveBeenCalledWith(
      'compose::add',
      { workers: ['judge-openai'], operation_id: observedOperation(iii) },
      { timeoutMs: 600_000 },
    )
    // It registers without a key of its own: it is pointed at Codex, not left asking for one.
    iii.state.registered.push('openai')
    iii.state.status.openai = { configured: false, reason: 'no API key' }
    await act(async () => iii.emit('engine::on-functions-changed', { event: 'functions_changed', functions: [] }))
    await settle()
    expect(iii.call).toHaveBeenCalledWith(
      'configuration::set',
      { id: 'judge-openai', value: { model: undefined, auth: 'codex' } },
      { timeoutMs: 10_000 },
    )
    // Answering now, while the default still cannot: the chat follows the new judge.
    iii.state.status.openai = { configured: true }
    await act(async () => iii.emit('configuration::on-updated', { id: 'judge-openai' }))
    await settle()
    expect(iii.call).toHaveBeenCalledWith(
      'configuration::set',
      { id: 'judge', value: { provider: 'openai' } },
      { timeoutMs: 10_000 },
    )
  }, 10_000)
})
