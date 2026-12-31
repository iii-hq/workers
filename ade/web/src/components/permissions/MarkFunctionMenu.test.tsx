// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type {
  LastingAnswer,
  loadMarkOffer,
  MarkChange,
  MarkEffect,
  MarkedCall,
  markFunction,
  undoMark,
} from '@/lib/backend/mark-function'
import { openGeneralSettingsRow } from '@/pages/Configuration/lib/reveal-general-row'
import { MarkFunctionMenu } from './MarkFunctionMenu'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const CHANGE: MarkChange = {
  before: { always_ask: null },
  after: { always_ask: ['mail::list'] },
}
const OK = {
  notSaved: null,
  notice: null,
  known: true,
  changed: false,
  made: false,
  change: null,
}
const SAVED = { ...OK, made: true, change: CHANGE }
const NOTHING_ELSE: MarkEffect = {
  asksOff: [],
  answersOff: [],
  configurationDenied: false,
}
const LAPTOP: MarkedCall = { functionId: 'mail::list', namespace: 'laptop' }

vi.mock('@/pages/Configuration/lib/reveal-general-row', () => ({
  openGeneralSettingsRow: vi.fn(),
}))

const gate = {
  load: vi.fn<typeof loadMarkOffer>(),
  mark: vi.fn<typeof markFunction>(),
  undo: vi.fn<typeof undoMark>(),
}

let root: Root
let host: HTMLElement

const render = (call: MarkedCall) =>
  act(async () =>
    root.render(
      <TooltipProvider delay={0}>
        <MarkFunctionMenu call={call} gate={gate} />
      </TooltipProvider>,
    ),
  )

const one = (selector: string, text = '') =>
  [...document.querySelectorAll<HTMLElement>(selector)].find((item) =>
    item.textContent?.includes(text),
  )

async function click(element: HTMLElement | undefined) {
  if (!element) throw new Error('nothing to click')
  await act(async () => element.click())
}

const open = () => click(one('button', 'From now on'))
const ALWAYS = 'Always ask me about this'
const NO_MORE = "Doesn't need me from now on"
const choose = async (label: string) => {
  await open()
  await click(one('[role="menuitem"]', label))
}
const status = () => one('[role="status"]')?.textContent
const alert = () => one('[role="alert"]')?.textContent

beforeEach(() => {
  gate.load.mockReset().mockResolvedValue({
    always_ask: NOTHING_ELSE,
    runs_unasked: NOTHING_ELSE,
  })
  gate.mark.mockReset().mockResolvedValue(SAVED)
  gate.undo.mockReset().mockResolvedValue(OK)
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

describe('the menu', () => {
  it('reads the gate only when it opens, and says what waits already', async () => {
    await render({ functionId: 'mail::list' })
    expect(gate.load).not.toHaveBeenCalled()
    await open()
    expect(gate.load).toHaveBeenCalledTimes(1)
    const menu = one('[role="menu"]')?.textContent
    expect(menu).toContain(ALWAYS)
    expect(menu).toContain(`${NO_MORE}Its worker says that it needs nobody.`)
    expect(menu).toContain('Counts from the next call.')
    expect(menu).toContain('still needs your answer')
  })

  it('offers nothing before the gate is read, or when it cannot be', async () => {
    gate.load.mockReturnValueOnce(new Promise(() => {}))
    await render({ functionId: 'mail::list' })
    await open()
    expect(one('[role="menuitem"]')).toBeUndefined()
    act(() => root.unmount())
    root = createRoot(host)
    gate.load.mockRejectedValueOnce(new Error('engine is away'))
    await render({ functionId: 'mail::list' })
    await open()
    expect(one('[role="menuitem"]')).toBeUndefined()
    expect(alert()).toContain('engine is away')
  })

  it('says why an answer is not possible, in its place', async () => {
    gate.load.mockResolvedValue({
      always_ask: NOTHING_ELSE,
      runs_unasked: 'A pattern covers it. That is in Settings.',
    })
    await render({ functionId: 'mail::list' })
    await open()
    expect(one('[role="menuitem"]', ALWAYS)).toBeDefined()
    expect(one('[role="menuitem"]', NO_MORE)).toBeUndefined()
    expect(one('[role="menu"]')?.textContent).toContain(
      "isn't possible here. A pattern covers it. That is in Settings.",
    )
    await click(one('[role="menuitem"]', 'Open Settings'))
    expect(openGeneralSettingsRow).toHaveBeenCalled()
    expect(gate.mark).not.toHaveBeenCalled()
  })

  it('leads to Settings only when the reason is there', async () => {
    gate.load.mockResolvedValue({
      always_ask: NOTHING_ELSE,
      runs_unasked: "Its worker doesn't say that it can.",
    })
    await render({ functionId: 'mail::list' })
    await open()
    expect(one('[role="menu"]')?.textContent).toContain("doesn't say that")
    expect(one('[role="menuitem"]', 'Open Settings')).toBeUndefined()
  })
})

describe('an answer', () => {
  const offering = (answer: LastingAnswer, effect: Partial<MarkEffect>) =>
    gate.load.mockResolvedValue({
      always_ask: NOTHING_ELSE,
      runs_unasked: NOTHING_ELSE,
      [answer]: { ...NOTHING_ELSE, ...effect },
    })
  const dialog = () => one('[role="alertdialog"]')
  const question = () => dialog()?.querySelector('p')?.textContent
  const confirm = (label: string) =>
    click(one('[role="alertdialog"] button', label))
  const ask = async (effect: Partial<MarkEffect> = {}) => {
    offering('runs_unasked', effect)
    await render(LAPTOP)
    await choose(NO_MORE)
    return question()
  }

  it('is saved for the call it was given, with an undo', async () => {
    await render(LAPTOP)
    await choose(ALWAYS)
    expect(gate.mark).toHaveBeenCalledWith(LAPTOP, 'always_ask', NOTHING_ELSE)
    expect(status()).toBe(
      'Saved. It asks you from the next call on, in every chat except where you approved it always.',
    )
    await click(one('button', 'Undo'))
    expect(gate.undo).toHaveBeenCalledWith(CHANGE, false)
    expect(status()).toBe('Undone.')
    expect(one('button', 'Undo')).toBeUndefined()
  })

  it('says before an undo that agents can then change settings', async () => {
    gate.undo.mockResolvedValueOnce({ ...OK, notSaved: 'last', opens: true })
    await render({ functionId: 'mail::list' })
    await choose(ALWAYS)
    await click(one('button', 'Undo'))
    expect(gate.undo).toHaveBeenCalledExactlyOnceWith(CHANGE, false)
    const dialog = document.querySelector('[role="alertdialog"]')
    expect(dialog?.textContent).toContain(
      'agents can call configuration::set, ensure, register and migrate again',
    )
    // Nothing is undone yet, and nothing says so.
    expect(status()).toContain('Saved.')
    await confirm('Undo')
    expect(gate.undo).toHaveBeenLastCalledWith(CHANGE, true)
    expect(status()).toBe('Undone.')
  })

  it('undoes at once, without that sentence, where nothing opens', async () => {
    await render({ functionId: 'mail::list' })
    await choose(ALWAYS)
    await click(one('button', 'Undo'))
    expect(document.querySelector('[role="alertdialog"]')).toBeNull()
    expect(document.body.textContent).not.toContain('configuration::set')
    expect(status()).toBe('Undone.')
  })

  it('that needs nobody any more always asks once more', async () => {
    expect(await ask()).toBe(
      'From the next call on, mail::list in namespace laptop runs without asking in every chat, whatever the agent gives it, unless one of your rules denies the call. This also counts for another worker that registers the same function there later. A chat with limits of its own can still ask, and if its worker says later that it needs a person, it asks again in Manual and Auto, except in chats where you approved it always. If its worker only takes back that it needs nobody, it stays like this until you change it in Settings.',
    )
    expect(gate.mark).not.toHaveBeenCalled()
    await confirm("Don't ask again")
    expect(gate.mark).toHaveBeenCalledWith(LAPTOP, 'runs_unasked', NOTHING_ELSE)
    expect(status()).toBe(
      'Saved. It doesn\'t ask from the next call on, except in chats with limits of their own. To take that back later, put it under "Always ask me" in Settings.',
    )
  })

  it('names everything else it changes', async () => {
    const effect: Partial<MarkEffect> = {
      asksOff: ['laptop/mail::list'],
    }
    const text = await ask(effect)
    expect(text).toContain(
      'It comes off your "Always ask me" list (laptop/mail::list).',
    )
    await confirm("Don't ask again")
    expect(gate.mark.mock.calls[0][2]).toEqual({ ...NOTHING_ELSE, ...effect })
  })

  it('writes nothing when that question is cancelled', async () => {
    await ask()
    await confirm('Cancel')
    expect(gate.mark).not.toHaveBeenCalled()
  })

  it('"always ask" is not asked about, and says in the menu what it takes away', async () => {
    offering('always_ask', {
      answersOff: ['laptop/mail::list'],
      configurationDenied: true,
    })
    await render(LAPTOP)
    await open()
    const item = one('[role="menuitem"]', ALWAYS)
    expect(item?.textContent).toContain(
      'Your earlier "Doesn\'t need me" goes (laptop/mail::list).',
    )
    expect(item?.textContent).toContain('no longer call configuration::set')
    await click(item)
    expect(dialog()).toBeUndefined()
    expect(gate.mark).toHaveBeenCalled()
  })

  it.each<[LastingAnswer, string, string]>([
    ['runs_unasked', NO_MORE, "Don't ask again"],
    ['always_ask', ALWAYS, 'Always ask me'],
  ])(
    '%s is asked anew when it changed meanwhile',
    async (answer, label, yes) => {
      gate.mark.mockResolvedValueOnce({
        ...OK,
        notSaved: 'This changed meanwhile.',
        changed: true,
      })
      const now: Partial<MarkEffect> = {
        asksOff: ['laptop/mail::list'],
        answersOff: ['desk/mail::list'],
      }
      offering(answer, now)
      // As the menu opens, it is still as it was.
      gate.load.mockResolvedValueOnce({
        always_ask: NOTHING_ELSE,
        runs_unasked: NOTHING_ELSE,
      })
      await render(LAPTOP)
      await choose(label)
      if (answer === 'runs_unasked') await confirm(yes)
      expect(alert()).toBe('Not saved: This changed meanwhile.')
      expect(question()).toMatch(
        /^This changed meanwhile\. From the next call on/,
      )
      expect(question()).toContain('list (laptop/mail::list)')
      expect(question()).toContain('goes (desk/mail::list)')
      await confirm(yes)
      expect(gate.mark).toHaveBeenLastCalledWith(LAPTOP, answer, {
        ...NOTHING_ELSE,
        ...now,
      })
      expect(status()).toContain('Saved.')
    },
  )

  it('shows that it is being saved, and takes no second one meanwhile', async () => {
    gate.mark.mockReturnValue(new Promise(() => {}))
    await render({ functionId: 'mail::list' })
    await choose(ALWAYS)
    expect(status()).toBe('Saving')
    expect(one('button', 'From now on')).toHaveProperty('disabled', true)
  })

  it('has nothing to undo when nothing changed', async () => {
    gate.mark.mockResolvedValue(OK)
    await render({ functionId: 'mail::list' })
    await choose(ALWAYS)
    expect(status()).toContain('Nothing to change')
    expect(one('button', 'Undo')).toBeUndefined()
  })

  it('that is saved but cannot be undone is not called unchanged', async () => {
    gate.mark.mockResolvedValue({ ...SAVED, change: null })
    await render({ functionId: 'mail::list' })
    await choose(ALWAYS)
    expect(status()).toContain('Saved.')
    expect(one('button', 'Undo')).toBeUndefined()
  })

  it('that is refused shows the reason and no undo', async () => {
    gate.mark.mockResolvedValue({ ...OK, notSaved: 'SCHEMA_INVALID' })
    await render({ functionId: 'mail::list' })
    await choose(ALWAYS)
    expect(alert()).toBe('Not saved: SCHEMA_INVALID')
    expect(one('button', 'Undo')).toBeUndefined()
  })

  it('that failed before anything was written says so', async () => {
    gate.mark.mockRejectedValue(new Error('engine is away'))
    await render({ functionId: 'mail::list' })
    await choose(ALWAYS)
    expect(alert()).toBe('Not saved: engine is away')
  })

  it('does not claim to be unsaved when nobody knows', async () => {
    gate.mark.mockResolvedValue({ ...OK, notSaved: 'timed out', known: false })
    await render({ functionId: 'mail::list' })
    await choose(ALWAYS)
    expect(alert()).toBe('Not known to be saved: timed out')
  })

  it('tells of a save that crossed another one, with the undo', async () => {
    gate.mark.mockResolvedValue({ ...SAVED, notice: 'Crossed.' })
    await render({ functionId: 'mail::list' })
    await choose(ALWAYS)
    expect(alert()).toContain('Saved.')
    expect(alert()).toContain('Crossed.')
    expect(one('button', 'Undo')).toBeDefined()
  })

  it('can be undone again when the undo is refused', async () => {
    gate.undo.mockResolvedValueOnce({ ...OK, notSaved: 'changed since' })
    await render({ functionId: 'mail::list' })
    await choose(ALWAYS)
    await click(one('button', 'Undo'))
    expect(alert()).toBe('Not undone: changed since')
    await click(one('button', 'Undo'))
    expect(gate.undo).toHaveBeenLastCalledWith(CHANGE, false)
    expect(status()).toBe('Undone.')
  })
})
