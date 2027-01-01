// @vitest-environment jsdom
import { act, type ReactNode, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { GiveDialog, TicketDialog } from '../src/agents'
import type { Message } from '../src/api'
import type { Asking } from '../src/ask'
import { AskingCard } from '../src/asking'
import { Composer, editMessage } from '../src/composer'
import { useActions } from '../src/conversation'
import { getDraft, setDraft } from '../src/drafts'
import { ChatModel } from '../src/model'
import { Preferences } from '../src/panels/preferences'
import { RATE } from '../src/pcm'
import { QuestionCard } from '../src/question'
import { Recorder } from '../src/recorder'
import { ScreenContext } from '../src/screen'

vi.mock('@iii-dev/console-ui', async () => (await import('./kit')).kit)

const me = { name: 'ana', display_name: 'Ana' }
let root: Root
let box: HTMLElement
beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: /reduced|fine/.test(query),
    addEventListener() {},
    removeEventListener() {},
  }))
  box = document.createElement('div')
  document.body.append(box)
  root = createRoot(box)
})
afterEach(async () => {
  await act(async () => root.unmount())
  box.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const fault = (code: string, message: string) => Object.assign(new Error(message), { code })
const message = (more: object = {}) =>
  ({
    id: 'm',
    conversation: 'c',
    seq: 3,
    thread: null,
    replies: null,
    person: me,
    mine: true,
    said: 'Friday at noon',
    text: 'Friday at noon',
    files: [],
    things: [],
    ask: null,
    voice: null,
    forward: null,
    ...more,
  }) as unknown as Message
/** Draws it in a page with this model. */
const draw = (what: ReactNode, model: object = {}) => {
  const screen = {
    me,
    model,
    people: [me],
    conversations: [],
    status: { can: { voice: true }, max_file_bytes: 1e9 },
    host: {},
    act: async (does: () => Promise<unknown>) =>
      does().then(
        () => true,
        () => false,
      ),
  }
  return act(async () => root.render(<ScreenContext.Provider value={screen as never}>{what}</ScreenContext.Provider>))
}
const later = (ms = 0) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)))
const all = <E extends HTMLElement>(selector: string) => [...box.querySelectorAll<E>(selector)]
const button = (says: string) =>
  all<HTMLButtonElement>('button').find((b) => says === (b.getAttribute('aria-label') ?? b.textContent))
/** As a browser does it: the button has the focus before it is pressed. */
const press = (b: HTMLElement | undefined) =>
  act(async () => {
    b?.focus()
    b?.click()
  })
const type = (field: HTMLInputElement, words: string) =>
  act(async () => {
    field.focus()
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(field, words)
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })

describe('how many of a choice', () => {
  const option = (text: string, mine: boolean) => ({
    text,
    mine,
    my_number: mine ? 1 : null,
    people: mine ? [me] : [],
    total: mine ? 1 : 0,
  })
  const ask = (several: boolean) => ({
    question: 'Which?',
    several,
    count: true,
    answered: 1,
    waiting: [],
    options: [option('A', true), option('B', false)],
  })
  const setup = async (several = false) => {
    const answers: string[] = []
    const answer = async (_: Message, p: { option: number; on: boolean; number?: number }) => {
      answers.push(`${'AB'[p.option]} ${p.on ? p.number : 'off'}`)
      // The worker takes a moment.
      await new Promise((done) => setTimeout(done, 2_000))
    }
    await draw(<QuestionCard canWrite message={message({ ask: ask(several) })} />, { answer })
    return answers
  }

  it('is not said of one that was let go for another, or taken back', async () => {
    const answers = await setup()
    await press(button('More'))
    await press(all('.tc-option')[1])
    await later(1_000)
    expect(answers).toEqual(['B 1'])
  })
  it('is not said of one that was taken back', async () => {
    const answers = await setup()
    await press(button('More'))
    await press(all('.tc-option')[0])
    await later(1_000)
    expect(answers).toEqual(['A off'])
  })
  it('is said once it rests, beside another choice too, and at once when the card goes', async () => {
    const answers = await setup(true)
    await press(button('More'))
    await press(button('More'))
    await press(all('.tc-option')[1])
    await later(1_000)
    expect(answers).toEqual(['B 1', 'A 3'])
    await press(button('More'))
    await draw(null)
    expect(answers).toEqual(['B 1', 'A 3', 'A 4'])
  })
})

describe('a choice that is empty', () => {
  const setup = async () => {
    let now: Asking = { question: 'Which?', options: ['A', 'B', 'C', 'D'], several: false, count: false }
    const Holder = () => {
      const [asking, set] = useState(now)
      now = asking
      return <AskingCard asking={asking} onChange={set} onDone={() => {}} onDrop={() => {}} short={false} />
    }
    await draw(<Holder />)
    await type(all<HTMLInputElement>('.tc-option input')[1], '')
    return () => now.options
  }
  it('is the only one that its X takes out, by the keyboard and by a press', async () => {
    const options = await setup()
    const out = all('.tc-option__out')[1]
    await act(async () => out.focus())
    expect(options()).toEqual(['A', '', 'C', 'D'])
    await press(out)
    expect(options()).toEqual(['A', 'C', 'D'])
  })
  it('keeps the focus while its X is pressed, where a pressed button gets none', async () => {
    await setup()
    const down = new MouseEvent('mousedown', { bubbles: true, cancelable: true })
    await act(async () => void all('.tc-option__out')[1].dispatchEvent(down))
    expect(down.defaultPrevented).toBe(true)
  })
  it('is gone once it is left', async () => {
    const options = await setup()
    await act(async () => all('.tc-option input')[2].focus())
    expect(options()).toEqual(['A', 'C', 'D'])
  })
})

describe('the words of a private conversation', () => {
  const setup = () => {
    const calls: [string, Record<string, unknown>][] = []
    const add = vi.fn()
    const call = async (name: string, payload: Record<string, unknown>) => {
      if (name === 'agent::list') return { agents: [], why: '' }
      calls.push([name, payload])
      if (!payload.sure) throw fault('LEAVES_PRIVATE', 'This conversation is private.')
      return name === 'ticket::make'
        ? { key: 'WEB-1', thing: { kind: 'ticket', id: '9', title: 'x', url: '', text: '', lanes: [] } }
        : { session: 's' }
    }
    return { calls, add, model: { call, errands: { add, held: async () => [{ id: 'old' }] } } }
  }
  const sure = (calls: [string, Record<string, unknown>][]) => calls.map(([, p]) => p.sure === true)

  for (const [what, first, yes] of [
    ['agent', 'Give it', 'Give it anyway'],
    ['ticket', 'Make it', 'Make it anyway'],
  ] as const) {
    it(`leave it for ${what} only with a yes that is no second press of the same button`, async () => {
      const { calls, model } = setup()
      const closed = vi.fn()
      const Dialog = what === 'agent' ? GiveDialog : TicketDialog
      await draw(<Dialog message={message()} onClose={closed} place="c" />, model)
      const button1 = button(first)
      await press(button1)
      await press(button1)
      // Enter, held in the field over it.
      await act(async () => {
        box.querySelector('form')?.requestSubmit()
        box.querySelector('form')?.requestSubmit()
      })
      expect(sure(calls)).toEqual([false])
      expect(button1?.isConnected).toBe(false)
      expect(document.activeElement?.textContent).toBe('This conversation is private.')
      expect(button(yes)?.type).toBe('button')
      await press(button(yes))
      expect(sure(calls)).toEqual([false, true])
      expect(closed).toHaveBeenCalledTimes(what === 'agent' ? 1 : 0)
    })
  }

  it('go with what waited there before, so that the answer is told from it', async () => {
    const { add, model } = setup()
    await draw(<GiveDialog message={message()} onClose={() => {}} />, model)
    await press(button('Give it'))
    await press(button('Give it anyway'))
    expect(add).toHaveBeenCalledWith({
      session: 's',
      name: 'Your agent',
      conversation: 'c',
      thread: null,
      before: ['old'],
    })
  })

  it('are said not to fit when the message has five cards already', async () => {
    const { model } = setup()
    const things = ['1', '2', '3', '4', '5'].map((id) => ({ kind: 'ticket', id })) as never
    setDraft('full', (d) => ({ ...d, things }))
    const closed = vi.fn()
    await draw(<TicketDialog message={message()} onClose={closed} place="full" />, model)
    await press(button('Make it'))
    await press(button('Make it anyway'))
    await press(button('Put it in a message'))
    expect(box.textContent).toContain('A message takes up to 5 cards. Take one out first.')
    expect(closed).not.toHaveBeenCalled()
  })
})

describe('a message that waits', () => {
  const card = (id: string) => ({ kind: 'ticket', id })
  const waits = message({ seq: 0, text: 'Look', said: 'Look', things: [card('1'), card('2')] })
  const Edit = () => {
    const { actions } = useActions(null, () => {})
    return (
      <button onClick={() => actions.takeBack(waits, true)} type="button">
        Edit
      </button>
    )
  }
  const setup = async (things: string[]) => {
    setDraft('c', (d) => ({ ...d, text: '', editing: null, things: things.map(card) as never }))
    const discard = vi.fn(async () => {})
    await draw(<Edit />, { discard, state: { kinds: [] }, subscribe: () => () => {} })
    await press(button('Edit'))
    return { discard, things: getDraft('c').things.map((t) => t.id) }
  }
  it('comes back into the field with its cards, each once', async () => {
    const { discard, things } = await setup(['2', '3', '4', '5'])
    expect([discard.mock.calls.length, things]).toEqual([1, ['1', '2', '3', '4', '5']])
  })
  it('stays where it is when the field has no room for its cards', async () => {
    const { discard, things } = await setup(['3', '4', '5', '6'])
    expect([discard.mock.calls.length, things]).toEqual([0, ['3', '4', '5', '6']])
  })
})

describe('what is said into the field', () => {
  const setup = async (answers: Record<string, unknown> = {}, thread?: string) => {
    let sound = (_: Float32Array) => {}
    const calls: string[] = []
    const call = async (name: string, payload: { as?: string } = {}) => {
      calls.push([name, payload.as].filter(Boolean).join(' '))
      if (name in answers) return answers[name]
      if (name === 'held::list') return { held: [] }
      if (name === 'voice::begin') return { id: 'r1', words: true, why: '', ask: null }
      if (name === 'voice::end')
        return payload.as === 'words' ? { text: 'at nine' } : { voice: { file: 'f', seconds: 3, peaks: [], words: '' } }
      return {}
    }
    const off = () => () => {}
    const iii = {
      on: off,
      observe: off,
      addConnectionStateListener: off,
      onConnection: off,
      call: (name: string, payload?: { as?: string }) => call(name.replace('chat-client::', ''), payload),
    }
    const model = new ChatModel(iii as never)
    const recorder = new Recorder(model, async (hears) => {
      sound = hears
      return { stop: async () => {} }
    })
    Object.defineProperty(model, 'recorder', { value: recorder })
    const send = vi.spyOn(model, 'send').mockImplementation(() => {})
    const c = { id: 'c', kind: 'open', title: 'general', people: [me], can_write: true }
    const key = thread ?? 'c'
    setDraft(key, (d) => ({ ...d, text: 'half a draft', editing: null, also: thread !== undefined, things: [] }))
    await draw(<Composer conversation={c as never} lastOwn={() => undefined} thread={thread} />, model)
    await act(async () => recorder.start(key, 'c'))
    await act(async () => {
      for (let i = 0; i < 30; i++) sound(new Float32Array(RATE / 10).fill(0.3))
    })
    return { recorder, send, calls }
  }

  it('goes into the draft while a message is open for change, and not over that one', async () => {
    const { recorder } = await setup()
    recorder.as('c', 'words')
    await act(async () => editMessage('c', message()))
    await press(button('Use the words'))
    await later()
    expect(getDraft('c')).toMatchObject({ text: 'half a draft at nine', editing: { text: 'Friday at noon' } })
    expect(box.querySelector('textarea')?.value).toBe('Friday at noon')
    expect(box.textContent).toContain('What you said waits in the field until this change is done.')
  })

  it('goes to the conversation, too, as it was ticked in the thread, which is seen while it records', async () => {
    const { send } = await setup({}, 'r')
    expect(
      all<HTMLInputElement>('.tc-rec input').map((i) => [i.ariaLabel ?? i.getAttribute('aria-label'), i.checked]),
    ).toEqual([['Also send to #general', true]])
    await press(button('Send it'))
    await later()
    expect(send).toHaveBeenCalledWith(expect.objectContaining({ thread: 'r', also: true, voice: expect.anything() }))
    expect(getDraft('r')).toMatchObject({ also: false, text: 'half a draft' })
  })

  it('goes to a service that writes it down only after a yes, and until then Words says why not', async () => {
    const ask = { service: 'elevenlabs', name: 'ElevenLabs' }
    const { recorder, calls } = await setup({
      'voice::begin': { id: 'r1', words: false, why: '', ask },
      'voice::agree': { words: true, why: '' },
    })
    expect(box.textContent).toContain('To write the words down, the sound goes to ElevenLabs.')
    const words = button('Words')
    expect(document.getElementById(words?.getAttribute('aria-describedby') ?? '')?.textContent).toContain('ElevenLabs')
    expect(words?.getAttribute('aria-disabled')).toBe('true')
    await press(words)
    expect(recorder.of('c').take?.as).toBe('voice')
    expect(button('Send it')?.disabled).toBe(false)
    expect(calls).not.toContain('voice::agree')
    await press(button('Let it'))
    expect(calls).toContain('voice::agree')
    expect(button('Let it')).toBeUndefined()
    expect(document.activeElement).toBe(button('Send it'))
    await press(button('Words'))
    expect(recorder.of('c').take?.as).toBe('words')
  })
})

describe('who writes down what the person says', () => {
  const setup = async (services: object[]) => {
    const calls: [string, unknown][] = []
    const state = { prefs: { level: 'all', keywords: [], quiet: null, sound: true, previews: true } }
    const call = async (name: string, payload: unknown) => {
      calls.push([name, payload])
      return name === 'voice::agreed' ? { services } : {}
    }
    const model = { call, state, readPrefs: async () => {}, subscribe: () => () => {} }
    await draw(<Preferences onClose={() => {}} />, model)
    return calls
  }
  it('stands in the preferences, and can be stopped there', async () => {
    const calls = await setup([{ service: 'elevenlabs', name: 'ElevenLabs' }])
    expect(box.textContent).toContain('ElevenLabs writes the words of your voice messages down')
    await press(button('Stop ElevenLabs'))
    expect(calls).toContainEqual(['voice::forget', { service: 'elevenlabs' }])
    expect(box.textContent).not.toContain('ElevenLabs')
  })
  it('is not spoken of while it is nobody', async () => {
    await setup([])
    expect(box.textContent).not.toContain('voice messages')
  })
})
