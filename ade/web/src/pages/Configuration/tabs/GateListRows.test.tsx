// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { type GateListsState, useGateLists } from '@/hooks/use-gate-lists'
import type {
  GateLists,
  GateListsView,
  saveGateListChanges,
} from '@/lib/backend/approval-gate-lists'
import type { FunctionEntry } from '@/lib/functions'
import { clearSaveNotices } from '@/lib/save-notices'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'
import { GateListRows } from './GateListRows'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const gate = vi.hoisted(() => ({
  load: vi.fn<() => Promise<GateListsView>>(),
  save: vi.fn<typeof saveGateListChanges>(),
  /** The entry was written, by whomever. */
  changed: [] as (() => void)[],
}))

vi.mock('@/lib/backend/approval-gate-watch', () => ({
  watchApprovalGateEntry: (onChange: () => void) => {
    gate.changed.push(onChange)
    return () => {}
  },
}))

vi.mock('@/lib/backend/approval-gate-lists', async (original) => ({
  ...(await original<typeof import('@/lib/backend/approval-gate-lists')>()),
  loadGateLists: gate.load,
  saveGateListChanges: gate.save,
}))

const FUNCTIONS: FunctionEntry[] = [
  { id: 'approval::resolve', description: '' },
  { id: 'bank::balance', description: '' },
  { id: 'bank::delete', description: '', needsHuman: true },
  { id: 'bank::pay', description: '', needsHuman: true },
  { id: 'bank::wipe', description: '', needsHuman: 'each_time' },
  { id: 'job::run', description: '', needsHuman: true },
  { id: 'job::run::stop', description: '', needsHuman: true },
]

function gateWith(
  lists: Partial<GateLists>,
  known: Partial<GateListsView['known']> = {},
): GateListsView {
  return {
    lists: { never: [], always_ask: [], needs_no_human: [], ...lists },
    known: { always_ask: true, needs_no_human: true, ...known },
  }
}

type Saved = Awaited<ReturnType<typeof saveGateListChanges>>

/** The lists stored after a save, and what is said about it. */
function savedAs(lists: Partial<GateLists>, said: Partial<Saved> = {}): Saved {
  return {
    lists: gateWith(lists).lists,
    notSaved: null,
    known: true,
    notice: null,
    missing: [],
    ...said,
  }
}

let root: Root
let host: HTMLElement

async function render() {
  await act(async () => {
    root.render(
      <TooltipProvider delay={0}>
        <ul>
          <GateListRows functions={FUNCTIONS} />
        </ul>
      </TooltipProvider>,
    )
  })
}

const row = (id: string) => document.getElementById(id)
const dialog = () => document.querySelector('[role="dialog"]')
const labelled = (label: string) =>
  document.querySelector<HTMLElement>(`[aria-label="${label}"]`)
const button = (within: Element | null, text: string) =>
  [...(within?.querySelectorAll('button') ?? [])].find(
    (item) => item.textContent === text,
  )
const ticked = (label: string) => labelled(label)?.getAttribute('aria-checked')

async function click(element: HTMLElement | null | undefined) {
  if (!element) throw new Error('nothing to click')
  await act(async () => element.click())
}

const manage = (id: string) => click(button(row(id), 'Manage'))

const written = () =>
  act(async () => {
    for (const changed of gate.changed) changed()
  })

beforeEach(() => {
  gate.load.mockReset()
  gate.save.mockReset()
  gate.changed = []
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => {
    root.unmount()
    clearSaveNotices()
  })
  host.remove()
})

describe('before the lists are read', () => {
  it('offers nothing to change while they load', async () => {
    gate.load.mockReturnValue(new Promise(() => {}))
    await render()
    const ask = row(GENERAL_ANCHOR.alwaysAsk)
    expect(ask?.textContent).toContain('Loading')
    expect(button(ask, 'Manage')?.disabled).toBe(true)
    expect(row(GENERAL_ANCHOR.needsNoHuman)).toBeNull()
  })

  it('says why they could not be read, and tries again', async () => {
    gate.load.mockRejectedValueOnce(new Error('engine is away'))
    await render()
    const ask = () => row(GENERAL_ANCHOR.alwaysAsk)
    expect(ask()?.textContent).toContain('Not loaded: engine is away')
    expect(button(ask(), 'Manage')).toBeUndefined()

    gate.load.mockResolvedValueOnce(gateWith({ always_ask: ['mail::*'] }))
    await click(button(ask(), 'Try again'))
    expect(ask()?.textContent).toContain('1 entry')
    expect(gate.save).not.toHaveBeenCalled()
  })
})

describe('a change', () => {
  it('is not saved before the lists are read, even when it is asked for', async () => {
    gate.load.mockReturnValue(new Promise(() => {}))
    let state: GateListsState | undefined
    function Probe() {
      state = useGateLists()
      return null
    }
    await act(async () => root.render(<Probe />))
    await act(async () =>
      state?.change({ list: 'always_ask', entry: 'a::b', listed: true }),
    )
    expect(gate.save).not.toHaveBeenCalled()
    expect(state?.view).toBeNull()
  })

  it('that is not known to be saved leaves no old lists', async () => {
    gate.load.mockResolvedValue(gateWith({ always_ask: ['mail::*'] }))
    gate.save.mockResolvedValue({
      ...savedAs({}),
      lists: null,
      known: false,
      notSaved: 'the engine is away',
    })
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await click(labelled('toggle bank::pay'))
    const ask = () => row(GENERAL_ANCHOR.alwaysAsk)
    expect(ask()?.textContent).toContain('Not loaded: the engine is away')
    expect(button(ask(), 'Manage')).toBeUndefined()
    expect(row(GENERAL_ANCHOR.needsNoHuman)).toBeNull()
    const said =
      'Not known to be saved: bank::pay on "Always ask me". the engine is away'
    expect(host.textContent).toContain(said)

    gate.load.mockResolvedValue(gateWith({ always_ask: ['a::b', 'c::d'] }))
    await click(button(ask(), 'Try again'))
    expect(ask()?.textContent).toContain('2 entries')
    expect(host.textContent).toContain(said)
    expect(dialog()).toBeNull()
  })

  it('that got no answer shows once it arrives', async () => {
    gate.load.mockResolvedValue(gateWith({ always_ask: ['mail::*'] }))
    gate.save.mockResolvedValue({
      ...savedAs({ always_ask: ['mail::*'] }),
      known: false,
      notSaved: 'timed out',
      missing: [{ list: 'always_ask', entry: 'bank::pay', listed: true }],
    })
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await click(labelled('toggle bank::pay'))
    expect(ticked('toggle bank::pay')).toBe('false')
    expect(host.textContent).toContain('Not known to be saved: bank::pay')
    gate.load.mockResolvedValue(
      gateWith({ always_ask: ['mail::*', 'bank::pay'] }),
    )
    await written()
    expect(ticked('toggle bank::pay')).toBe('true')
  })

  it('closes the dialog when the gate no longer has its list', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    await render()
    await manage(GENERAL_ANCHOR.needsNoHuman)
    expect(dialog()).not.toBeNull()
    gate.load.mockResolvedValue(gateWith({}, { needs_no_human: false }))
    await written()
    expect(labelled('toggle bank::pay')).toBeNull()
    // It doesn't open by itself when the list is back.
    gate.load.mockResolvedValue(gateWith({}))
    await written()
    expect(row(GENERAL_ANCHOR.needsNoHuman)).not.toBeNull()
    expect(labelled('toggle bank::pay')).toBeNull()
  })

  it('stays on the page while somebody else changes the lists', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    gate.save.mockReturnValue(new Promise(() => {}))
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await click(labelled('toggle bank::pay'))
    gate.load.mockResolvedValue(gateWith({ always_ask: ['bank::balance'] }))
    await written()
    expect(ticked('toggle bank::balance')).toBe('true')
    expect(ticked('toggle bank::pay')).toBe('true')
  })
})

describe('the rows', () => {
  it('leave out a list this gate does not have', async () => {
    gate.load.mockResolvedValue(gateWith({}, { needs_no_human: false }))
    await render()
    expect(row(GENERAL_ANCHOR.alwaysAsk)).not.toBeNull()
    expect(row(GENERAL_ANCHOR.needsNoHuman)).toBeNull()
  })

  it('show `never` only when it lists something, without a control', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    await render()
    expect(host.textContent).not.toContain('Never run')
    act(() => root.unmount())
    root = createRoot(host)
    gate.load.mockResolvedValue(gateWith({ never: ['shell::*', 'db::drop'] }))
    await render()
    const never = [...host.querySelectorAll('li')].find((item) =>
      item.textContent?.startsWith('Never run'),
    )
    expect(never?.textContent).toContain('2 entries')
    expect(never?.textContent).toContain('shell::*')
    expect(never?.querySelector('button')).toBeNull()
  })

  it('say that asking wins for what is on both lists', async () => {
    gate.load.mockResolvedValue(
      gateWith({
        always_ask: ['bank::pay', 'mail::*'],
        needs_no_human: ['bank::pay'],
      }),
    )
    await render()
    expect(host.textContent).toContain('On both lists: bank::pay. Asking wins.')
  })

  it.each([
    ['bank::pay', 'laptop/bank::pay'],
    ['laptop/bank::pay', 'bank::pay'],
  ])('say so for %s beside %s', async (asked, ignored) => {
    gate.load.mockResolvedValue(
      gateWith({
        always_ask: [asked, 'desk/mail::send'],
        needs_no_human: [ignored, 'laptop/mail::send'],
      }),
    )
    await render()
    expect(host.textContent).toContain(
      `On both lists: ${ignored}, ${asked}. Asking wins.`,
    )
  })

  it('say that a pattern wins too, without reading what it covers', async () => {
    gate.load.mockResolvedValue(gateWith({ always_ask: ['mail::*'] }))
    await render()
    expect(host.textContent).toContain(
      'A pattern under "Always ask me" also wins for every function it covers.',
    )
    act(() => root.unmount())
    root = createRoot(host)
    gate.load.mockResolvedValue(gateWith({ always_ask: ['mail::send'] }))
    await render()
    expect(host.textContent).not.toContain('also wins')
  })

  it('say what the lists do', async () => {
    gate.load.mockResolvedValue(gateWith({ never: ['db::drop'] }))
    await render()
    expect(host.textContent).toContain('change it with configuration::set')
    await manage(GENERAL_ANCHOR.alwaysAsk)
    const text = dialog()?.textContent
    expect(text).toContain('An "approve always" for exactly that function')
    expect(text).toContain('an entry with a namespace of its own, only there')
    expect(text).toContain('What a rule or the policy denies stays denied.')
    await click(button(dialog(), 'Done'))
    await manage(GENERAL_ANCHOR.needsNoHuman)
    expect(dialog()?.textContent).toContain(
      'the mode, your rules and your other lists still decide',
    )
    expect(text).toContain(
      "agents can't call configuration::set, ensure, register or migrate. With all of them empty, the mode and your rules decide about that again, but a change of these settings still waits for you.",
    )
  })

  it('read the lists again when one is opened', async () => {
    gate.load.mockResolvedValueOnce(gateWith({}))
    await render()
    gate.load.mockResolvedValueOnce(gateWith({ always_ask: ['new::*'] }))
    await manage(GENERAL_ANCHOR.alwaysAsk)
    expect(gate.load).toHaveBeenCalledTimes(2)
    expect(labelled('Remove new::*')).not.toBeNull()
  })

  it('promise no more than the mark being ignored', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    await render()
    expect(row(GENERAL_ANCHOR.needsNoHuman)?.textContent).toContain(
      'That allows nothing by itself.',
    )
  })
})

describe('changing a list', () => {
  it('adds a destructive function to "always ask" at once', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    gate.save.mockResolvedValue(savedAs({ always_ask: ['bank::delete'] }))
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await click(labelled('toggle bank::delete'))
    expect(gate.save).toHaveBeenCalledWith([
      { list: 'always_ask', entry: 'bank::delete', listed: true },
    ])
    expect(ticked('toggle bank::delete')).toBe('true')
    expect(labelled('toggle approval::resolve')).toBeNull()
  })

  const question = () => document.querySelector('[role="alertdialog"]')

  it('offers only marked functions for the mark, and always asks once more', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    gate.save.mockResolvedValue(savedAs({ needs_no_human: ['bank::pay'] }))
    await render()
    await manage(GENERAL_ANCHOR.needsNoHuman)
    expect(labelled('toggle bank::balance')).toBeNull()

    // Nothing in this name says that it changes anything.
    await click(labelled('toggle bank::pay'))
    expect(gate.save).not.toHaveBeenCalled()
    expect(question()?.textContent).toContain('Ignore the mark of bank::pay?')
    expect(question()?.textContent).not.toContain('every single call')
    expect(question()?.textContent).toContain(
      'waits for you only if it is under Always ask me',
    )
    await click(button(question(), 'Ignore mark'))
    expect(gate.save).toHaveBeenCalledWith([
      { list: 'needs_no_human', entry: 'bank::pay', listed: true },
    ])
  })

  it('writes nothing when that question is cancelled', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    await render()
    await manage(GENERAL_ANCHOR.needsNoHuman)
    await click(labelled('toggle bank::pay'))
    await click(button(question(), 'Cancel'))
    expect(gate.save).not.toHaveBeenCalled()
  })

  it('names a mark that wants a person for every single call', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    await render()
    await manage(GENERAL_ANCHOR.needsNoHuman)
    await click(labelled('toggle bank::wipe'))
    expect(question()?.textContent).toContain(
      'Its worker wants a person for every single call.',
    )
  })

  it('asks once for a whole branch, with the number of functions', async () => {
    gate.load.mockResolvedValue(gateWith({ needs_no_human: ['bank::delete'] }))
    gate.save.mockResolvedValue(savedAs({}))
    await render()
    await manage(GENERAL_ANCHOR.needsNoHuman)
    await click(labelled('toggle all in bank'))
    expect(question()?.textContent).toContain(
      'Ignore the marks of 2 functions?',
    )
    expect(question()?.textContent).toContain(
      'For bank::wipe the worker wants a person for every single call.',
    )
    await click(button(question(), 'Ignore 2 marks'))
    expect(gate.save.mock.calls[0][0].map((item) => item.entry)).toEqual([
      'bank::pay',
      'bank::wipe',
    ])
  })

  it('takes off a function that is also a group, and not its children', async () => {
    gate.load.mockResolvedValue(
      gateWith({ always_ask: ['job::run', 'job::run::stop'] }),
    )
    gate.save.mockResolvedValue(savedAs({ always_ask: ['job::run::stop'] }))
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    expect(labelled('Remove job::run::stop')).toBeNull()
    await click(labelled('Remove job::run'))
    expect(gate.save).toHaveBeenCalledWith([
      { list: 'always_ask', entry: 'job::run', listed: false },
    ])
    expect(ticked('toggle job::run::stop')).toBe('true')
  })

  it('shows what the picker cannot, and takes one entry off', async () => {
    gate.load.mockResolvedValue(
      gateWith({
        always_ask: [
          'mail::*',
          'laptop/shell::exec',
          'gone::away',
          'bank::pay',
        ],
      }),
    )
    gate.save.mockResolvedValue(
      savedAs({ always_ask: ['mail::*', 'gone::away', 'bank::pay'] }),
    )
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    for (const entry of ['mail::*', 'laptop/shell::exec', 'gone::away']) {
      expect(labelled(`Remove ${entry}`)).not.toBeNull()
    }
    expect(labelled('Remove bank::pay')).toBeNull()
    await click(labelled('Remove laptop/shell::exec'))
    expect(gate.save).toHaveBeenCalledWith([
      { list: 'always_ask', entry: 'laptop/shell::exec', listed: false },
    ])
    expect(labelled('Remove laptop/shell::exec')).toBeNull()
    expect(labelled('Remove mail::*')).not.toBeNull()
  })

  it('opens with the focus on Done, not on a Remove button', async () => {
    gate.load.mockResolvedValue(gateWith({ always_ask: ['mail::*'] }))
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await vi.waitFor(() =>
      expect(document.activeElement?.textContent).toBe('Done'),
    )
  })

  it('saves a whole branch in one go', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    gate.save.mockResolvedValue(savedAs({}))
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await click(labelled('toggle all in bank'))
    expect(gate.save).toHaveBeenCalledTimes(1)
    expect(gate.save.mock.calls[0][0].map((item) => item.entry)).toEqual([
      'bank::balance',
      'bank::delete',
      'bank::pay',
      'bank::wipe',
    ])
  })

  it('keeps a second click made while the first is being saved', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    let finish: (saved: Saved) => void = () => {}
    gate.save.mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve
      }),
    )
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await click(labelled('toggle bank::pay'))
    await click(labelled('toggle bank::balance'))
    expect(gate.save).toHaveBeenCalledTimes(1)
    expect(ticked('toggle bank::pay')).toBe('true')
    expect(ticked('toggle bank::balance')).toBe('true')

    const both = savedAs({ always_ask: ['bank::pay', 'bank::balance'] })
    gate.save.mockResolvedValueOnce(both)
    await act(async () => finish(savedAs({ always_ask: ['bank::pay'] })))
    expect(gate.save).toHaveBeenLastCalledWith([
      { list: 'always_ask', entry: 'bank::balance', listed: true },
    ])
    expect(ticked('toggle bank::balance')).toBe('true')
    expect(document.querySelector('[role="status"]')).toBeNull()
  })

  const refusal = (entry: string) =>
    savedAs(
      { always_ask: ['mail::*'] },
      {
        notSaved: 'SCHEMA_INVALID',
        missing: [{ list: 'always_ask', entry, listed: true }],
      },
    )
  const NOT_SAVED = 'Not saved: bank::pay on "Always ask me". SCHEMA_INVALID'

  it('puts the list back and names what is not saved, and why', async () => {
    gate.load.mockResolvedValue(gateWith({ always_ask: ['mail::*'] }))
    gate.save.mockResolvedValue(refusal('bank::pay'))
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await click(labelled('toggle bank::pay'))
    expect(ticked('toggle bank::pay')).toBe('false')
    expect(labelled('Remove mail::*')).not.toBeNull()
    expect(dialog()?.querySelector('[role="alert"]')?.textContent).toBe(
      NOT_SAVED,
    )
    await click(button(dialog(), 'Done'))
    expect(host.textContent).toContain(NOT_SAVED)
    expect(row(GENERAL_ANCHOR.alwaysAsk)?.textContent).toContain('1 entry')
  })

  it('keeps the reason past the next click, until it is read', async () => {
    gate.load.mockResolvedValue(gateWith({ always_ask: ['mail::*'] }))
    gate.save.mockResolvedValueOnce(refusal('bank::pay'))
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await click(labelled('toggle bank::pay'))
    gate.save.mockResolvedValueOnce(refusal('bank::balance'))
    await click(labelled('toggle bank::balance'))
    gate.save.mockResolvedValueOnce(savedAs({ always_ask: ['bank::wipe'] }))
    await click(labelled('toggle bank::wipe'))
    const alert = () => dialog()?.querySelector('[role="alert"]')?.textContent
    expect(alert()).toContain(NOT_SAVED)
    expect(alert()).toContain('Not saved: bank::balance on "Always ask me"')
    await click(button(dialog(), 'Got it'))
    expect(alert()).toBeUndefined()
  })

  it('keeps what a save says that ended after the page closed', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    let finish: (saved: Saved) => void = () => {}
    gate.save.mockReturnValueOnce(
      new Promise((resolve) => {
        finish = resolve
      }),
    )
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await click(labelled('toggle bank::pay'))
    act(() => root.unmount())
    await act(async () => finish(refusal('bank::pay')))
    root = createRoot(host)
    await render()
    expect(host.textContent).toContain(NOT_SAVED)
    await click(button(host, 'Got it'))
    act(() => root.unmount())
    root = createRoot(host)
    await render()
    expect(host.textContent).not.toContain('Not saved')
  })

  it('says "not saved" of a write that was never made, though nothing can be read', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    gate.save.mockResolvedValue({
      ...savedAs({}),
      lists: null,
      notSaved: 'the engine is away',
    })
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await click(labelled('toggle bank::pay'))
    expect(host.textContent).toContain(
      'Not saved: bank::pay on "Always ask me". the engine is away',
    )
  })

  it('tells of a save that crossed another one, also when it worked', async () => {
    gate.load.mockResolvedValue(gateWith({}))
    gate.save.mockResolvedValue(
      savedAs(
        { always_ask: ['bank::pay', 'their::own'] },
        { notice: 'Crossed.' },
      ),
    )
    await render()
    await manage(GENERAL_ANCHOR.alwaysAsk)
    await click(labelled('toggle bank::pay'))
    expect(ticked('toggle bank::pay')).toBe('true')
    expect(labelled('Remove their::own')).not.toBeNull()
    expect(dialog()?.querySelector('[role="alert"]')?.textContent).toBe(
      'Crossed.',
    )
  })
})
