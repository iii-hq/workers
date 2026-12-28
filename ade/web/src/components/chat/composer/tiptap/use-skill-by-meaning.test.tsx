// @vitest-environment jsdom
import { undo } from '@tiptap/pm/history'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { SkillEntry } from '@/lib/backend/directory-prompts'
import { chatSkills } from '@/lib/chat-skills'
import { insertIntoComposer } from '@/lib/composer-insert'
import { holdComposerPlace, type PlacedWords } from '@/lib/composer-place'
import {
  resetSkillMeaningForTests,
  saveSkillMeaningOn,
} from '@/lib/skill-meaning-source'
import {
  resetSkillPhrasesForTests,
  saveSkillPhrasesOn,
  seedSkillPhrasesForTests,
} from '@/lib/skill-phrase-source'
import type { QueuedForEdit } from '../../queue-history'
import { RichComposerFromProps } from './like-classic/props.fixture'
import { litPhrases } from './skill-phrases'

/** "tell me when CI is done", in the editor the chat really mounts, with a
 *  made-up judge. */

const call = vi.hoisted(() => vi.fn())
const registered = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<object>()),
  getIiiClient: async () => ({ call }),
}))
vi.mock('@/lib/function-presence', () => ({ functionRegistered: registered }))

const row = (id: string, phrases?: string[]): SkillEntry => ({
  id,
  title: id,
  description: `What ${id} does`,
  modified_at: '',
  disable_model_invocation: false,
  source: { kind: 'global' },
  ...(phrases ? { phrases, phrases_by: 'person' as const } : {}),
})
const SKILLS: SkillEntry[] = [
  row('babysit-pr', ['babysit']),
  row('polish', ['polish']),
  row('notes'),
  { ...row('tidy', ['tidy up']), phrases_by: 'skill' },
]
const CI = 'tell me when CI is done'

/** What the judge says to a sentence; to any other "none of these". */
let says: Record<string, [string, number]>
let models: object[]
let evaluate: (sentence: string) => Promise<unknown>

type Props = Parameters<typeof RichComposerFromProps>[0]
let roots: Root[]
const onSubmit = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches: false,
    media,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  for (const prototype of [Range.prototype, Element.prototype]) {
    Object.assign(prototype, {
      getClientRects: () => [new DOMRect()],
      getBoundingClientRect: () => new DOMRect(),
    })
  }
  Object.assign(document, { elementFromPoint: () => null })
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] })
  localStorage.clear()
  resetSkillPhrasesForTests()
  resetSkillMeaningForTests()
  seedSkillPhrasesForTests(SKILLS)
  saveSkillMeaningOn(true)
  onSubmit.mockReset()
  registered.mockReset()
  registered.mockResolvedValue(true)
  says = { [CI]: ['babysit-pr', 0.9] }
  models = [{ name: 'made-up' }]
  evaluate = async (sentence) => {
    const [choice, confidence] = says[sentence] ?? ['none of these', 0.95]
    return {
      status: 'ok',
      results: { sentence: { answers: { skill: { choice, confidence } } } },
    }
  }
  call.mockReset()
  call.mockImplementation(async (id: string, payload) => {
    if (id === 'judge::models::list') return { status: 'ok', models }
    if (id === 'judge::evaluate') {
      return evaluate(payload.evaluations[0].state.sentence)
    }
    throw { code: 'function_not_found' }
  })
  roots = []
})
afterEach(async () => {
  await act(async () => {
    for (const root of roots) root.unmount()
  })
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

const show = (root: Root, props: Partial<Props>) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <RichComposerFromProps
          model="made-up::model"
          modelOptions={[]}
          permissionMode="manual"
          thinkingLevel="default"
          onModelChange={vi.fn()}
          onThinkingLevelChange={vi.fn()}
          onPermissionModeChange={vi.fn()}
          onSubmit={onSubmit}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
const open = async (props: Partial<Props> = {}) => {
  const root = createRoot(
    document.body.appendChild(document.createElement('div')),
  )
  roots.push(root)
  await show(root, props)
  return root
}
const close = (root: Root) =>
  act(async () => {
    roots.splice(roots.indexOf(root), 1)
    root.unmount()
  })
const field = (n = 0) =>
  document.querySelectorAll<HTMLElement>('.composer-rich')[n]
const editor = (n = 0) =>
  (field(n) as unknown as { editor: import('@tiptap/core').Editor }).editor
const type = (text: string, n = 0) =>
  act(async () => {
    editor(n).view.focus()
    for (const char of text) {
      editor(n).view.dispatch(editor(n).state.tr.insertText(char))
    }
  })
const pass = (ms: number) =>
  act(async () => void (await vi.advanceTimersByTimeAsync(ms)))
const rest = () => pass(1_100)
const press = async (key: string) => {
  const event = new KeyboardEvent('keydown', {
    key,
    bubbles: true,
    cancelable: true,
  })
  await act(async () => void field().dispatchEvent(event))
  return event
}
const caretTo = (pos: number) =>
  act(async () => void editor().commands.setTextSelection(pos))
const back = () =>
  act(async () => void undo(editor().state, editor().view.dispatch))
const send = async () => {
  await act(async () =>
    document.querySelector<HTMLElement>('[aria-label="send message"]')?.click(),
  )
  return onSubmit.mock.lastCall?.[0]
}
/** The lit words, `?` behind an offer. */
const lit = (n = 0) =>
  litPhrases(editor(n).state).map(
    ({ from, to, going }) =>
      editor(n).state.doc.textBetween(from, to, ' ') +
      (going.length ? '' : '?'),
  )
/** Everything a judge was called for. The box asks the engine other things. */
const judged = () =>
  call.mock.calls.filter(([id]) => String(id).startsWith('judge::'))
const questions = () =>
  call.mock.calls.filter(([id]) => id === 'judge::evaluate')
/** The sentences that left the page. */
const sent = () =>
  questions().map(([, payload]) => payload.evaluations[0].state.sentence)

it('offers the skill after a rest, and takes it along once Tab says so', async () => {
  await open()
  await type(CI)
  await pass(900)
  expect(sent()).toEqual([])
  await pass(200)
  expect(sent()).toEqual([CI])
  expect(lit()).toEqual([`${CI}?`])
  expect(field().querySelector('.composer-phrase-offer')?.textContent).toBe(CI)
  expect(document.querySelector('[role="status"]')?.textContent).toContain(
    'Can use the skill babysit-pr',
  )
  expect((await press('Tab')).defaultPrevented).toBe(true)
  expect(lit()).toEqual([CI])
  expect((await send()).skills).toEqual(['babysit-pr'])
})

// Prevents: a skill nobody chose goes along by itself.
it('leaves the message alone when nobody took the offer', async () => {
  await open()
  await type(CI)
  await rest()
  expect(lit()).toEqual([`${CI}?`])
  expect((await send()).skills).toBeUndefined()
})

// Prevents: a draft leaves the page although nobody asked for that.
it('asks nothing while it is off, by itself or with the phrases', async () => {
  saveSkillMeaningOn(false)
  await open()
  await type(CI)
  await rest()
  await act(async () => {
    saveSkillMeaningOn(true)
    saveSkillPhrasesOn(false)
  })
  await type(' today')
  await rest()
  expect(judged()).toEqual([])
})

// Prevents: what was written for a command leaves the page.
// Prevents: a skill that is off takes the place of one that would fit, and the
// judge reads what it is for.
it('leaves out the skills that are off in the chat', async () => {
  const chat = chatSkills({
    chatId: 'meaning',
    project: { skills: { notes: false }, servers: {} },
    general: { skills: {}, servers: {} },
    write: () => {},
  })
  const root = await open({ chatSkills: chat })
  await type(CI)
  await rest()
  expect(sent()).toEqual([CI])
  const question = JSON.stringify(questions()[0])
  expect(question).toContain('What polish does')
  expect(question).not.toContain('What notes does')
  // Told the same again, with the same list: nothing is asked twice.
  await show(root, { chatSkills: { ...chat } })
  await caretTo(1)
  await type(' ')
  await rest()
  expect(sent()).toEqual([CI])
})

it('asks nothing about a command, whoever gets its words', async () => {
  await open()
  for (const command of ['/goal', '/side', '/kanban:standup']) {
    await act(async () => void editor().commands.clearContent())
    await type(`${command} ${CI}`)
    await rest()
  }
  expect(judged()).toEqual([])
})

it('asks the judge of its chat, and none when the chat has it off', async () => {
  const other = await open({ judge: 'made-up' })
  await type(CI)
  await rest()
  expect(questions()[0][1].provider).toBe('made-up')
  await close(other)
  const usual = await open({})
  await type(CI)
  await rest()
  expect(questions()[1][1]).not.toHaveProperty('provider')
  await close(usual)
  await open({ judge: 'off' })
  await type(CI)
  await rest()
  expect(questions()).toHaveLength(2)
  expect(lit()).toEqual([])
})

it('asks once for a sentence, and one for each rest', async () => {
  await open()
  // After a full stop a small letter goes on with the sentence.
  await type(`Look at the login page! ${CI}`)
  await rest()
  expect(sent()).toEqual([CI])
  await type('!')
  await act(async () => void editor().commands.undo())
  await rest()
  // Known by now, so the rest goes to the other one.
  expect(sent()).toEqual([CI, 'Look at the login page!'])
  await type(' ')
  await rest()
  expect(sent()).toHaveLength(2)
})

it('never asks two things at once, also from two chats', async () => {
  const answers: (() => void)[] = []
  const answer = evaluate
  evaluate = async (sentence) => {
    await new Promise<void>((resolve) => answers.push(resolve))
    return answer(sentence)
  }
  await open({ sessionId: 'a', composerId: 'a' })
  await open({ sessionId: 'b', composerId: 'b' })
  await type('Look at the login page', 0)
  await type(CI, 1)
  await rest()
  expect(sent()).toHaveLength(1)
  await act(async () => answers.shift()?.())
  await rest()
  expect(sent()).toEqual(['Look at the login page', CI])
  await act(async () => answers.shift()?.())
  await pass(0)
  expect(lit(0)).toEqual([])
  expect(lit(1)).toEqual([`${CI}?`])
})

// Prevents: the answer to words that are gone lights up other ones.
it('drops an answer that comes after the sentence was changed', async () => {
  let arrive = () => {}
  const answer = evaluate
  evaluate = async (sentence) => {
    await new Promise<void>((resolve) => (arrive = resolve))
    return answer(sentence)
  }
  await open()
  await type(CI)
  await rest()
  await type(' in the docs')
  await act(async () => arrive())
  await pass(0)
  expect(lit()).toEqual([])
})

it('ends an offer when its sentence changes, and keeps one that was taken', async () => {
  await open()
  await type(CI)
  await rest()
  await type(' with it')
  expect(lit()).toEqual([])
  for (let n = 0; n < ' with it'.length; n += 1) {
    await act(async () => {
      const { tr, selection } = editor().state
      editor().view.dispatch(tr.delete(selection.from - 1, selection.from))
    })
  }
  expect(lit()).toEqual([`${CI}?`])
  await press('Tab')
  // Prevents: one more word, and the skill that was taken stays behind.
  await caretTo(5)
  await type(', please,')
  expect(lit()).toEqual(['tell, please, me when CI is done'])
  expect((await send()).skills).toEqual(['babysit-pr'])
})

it('is taken back by Escape, for this message, until an undo', async () => {
  says[`${CI}.`] = ['babysit-pr', 0.9]
  await open()
  await type(CI)
  await rest()
  await press('Tab')
  expect((await press('Escape')).defaultPrevented).toBe(true)
  expect(lit()).toEqual([])
  await type('. ')
  await rest()
  expect(sent()).toEqual([CI, `${CI}.`])
  expect(lit()).toEqual([])
  await back()
  await back()
  expect(lit()).toEqual([CI])
  await back()
  expect(lit()).toEqual([`${CI}?`])
  expect(editor().getText()).toBe(CI)
})

// Prevents: an offer is a step of its own, and an undo seems to do nothing.
it('is no step in the undo history', async () => {
  await open()
  await type(CI)
  await rest()
  await back()
  expect(editor().getText()).toBe('')
})

it('gives way to a phrase in the same sentence', async () => {
  await open()
  await type('babysit this pull request please')
  await rest()
  expect(sent()).toEqual([])
  await act(async () => void editor().commands.clearContent())
  await type(CI)
  await rest()
  await caretTo(1)
  await type('polish it and ')
  expect(lit()).toEqual(['polish'])
})

// Prevents: a phrase written into the sentence throws the taken skill out.
it('goes along beside a phrase when it was taken before', async () => {
  await open()
  await type(CI)
  await rest()
  await press('Tab')
  await caretTo(5)
  await type(' polish,')
  expect(lit()).toEqual(['polish', ', me when CI is done'])
  expect((await send()).skills).toEqual(['polish', 'babysit-pr'])
})

// Prevents: words of other people go to the judge.
it('asks only about the person’s own words', async () => {
  await open({ composerId: 'box' })
  await act(async () => void insertIntoComposer(CI, { composerId: 'box' }))
  await rest()
  expect(sent()).toEqual([])
  await act(async () => void editor().commands.clearContent())
  await type(`/compact and ${CI}`)
  await rest()
  expect(sent()).toEqual([])
  await act(async () => void editor().commands.clearContent())
  await act(async () => {
    holdComposerPlace(field())?.insert(CI, { heard: CI })
  })
  await rest()
  expect(sent()).toEqual([CI])
  expect(lit()).toEqual([`${CI}?`])
})

it('says nothing on a failure, and doesn’t ask again', async () => {
  const log = vi.spyOn(console, 'warn').mockImplementation(() => {})
  evaluate = async () => ({ status: 'error', code: 'missing_key', stats: {} })
  await open()
  await type(CI)
  await rest()
  await type(' ')
  await rest()
  expect(sent()).toHaveLength(1)
  expect(lit()).toEqual([])
  expect(log.mock.calls).toEqual([['[skill-meaning] no answer: missing_key']])
})

// Prevents: a judge that hangs keeps every later sentence from being asked.
it('gives up after three seconds', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  const answer = evaluate
  evaluate = () => new Promise(() => {})
  await open()
  await type('Look at the login page! ')
  await rest()
  evaluate = answer
  await pass(3_000)
  await type(CI)
  await rest()
  expect(lit()).toEqual([`${CI}?`])
  expect(questions()[0][1].timeout_ms).toBeLessThanOrEqual(3_000)
})

it('calls no judge that isn’t there', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  registered.mockResolvedValue(false)
  await open()
  await type(CI)
  await rest()
  expect(judged()).toEqual([])
})

it('offers a judge no more skills than it takes', async () => {
  models = [{ name: 'large' }, { name: 'small', max_options: 2 }]
  await open()
  await type(CI)
  await rest()
  const { criteria } = questions()[0][1].evaluations[0].questions.skill
  expect(Object.keys(criteria)).toHaveLength(2)
  await type(' and the docs')
  await rest()
  expect(
    call.mock.calls.filter(([id]) => id === 'judge::models::list'),
  ).toHaveLength(1)
})

it('is as it was after a look at another chat', async () => {
  const root = await open({ sessionId: 'a' })
  await type(CI)
  await rest()
  await press('Tab')
  await close(root)
  await open({ sessionId: 'a', initialText: CI })
  expect(lit()).toEqual([CI])
  await rest()
  expect(sent()).toHaveLength(1)
})

/** Opens a message that waits in the queue. */
const onEditQueued = vi.fn()
const openQueued = async (text: string, skills: string[] = []) => {
  onEditQueued.mockReset()
  const waiting: QueuedForEdit = { id: 'q1', text, attachments: [], skills }
  const root = await open({
    sessionId: 'a',
    queuedForEdit: [waiting],
    onEditQueued,
    onReserveQueued: async () => true,
    onReleaseQueued: vi.fn(),
    onAbandonQueued: vi.fn(),
    onBrowseChange: vi.fn(),
  })
  await press('ArrowUp')
  expect(editor().getText()).toBe(text)
  return root
}
const edited = async () => {
  await press('Enter')
  return onEditQueued.mock.lastCall?.[1]
}

// Prevents: a waiting message is changed, and loses the skill it was sent with.
it('keeps the skill of a message that waits in the queue', async () => {
  await openQueued(CI, ['babysit-pr'])
  expect(lit()).toEqual([CI])
  await type(' today')
  expect((await edited()).skills).toEqual(['babysit-pr'])
})

// Prevents: of two skills one is lost, because both stood for the same words.
it('keeps two skills of one message, also after a look at another chat', async () => {
  const root = await openQueued(CI, ['babysit-pr', 'notes'])
  expect(lit()).toEqual([CI])
  // Tab goes through the skills of a phrase, and would drop one here.
  expect((await press('Tab')).defaultPrevented).toBe(false)
  await close(root)
  await open({ sessionId: 'a', initialText: CI })
  expect((await send()).skills).toEqual(['babysit-pr', 'notes'])
})

// Prevents: an undo takes a skill away that the message was sent with, because
// the draft before the edit was kept before the list of skills was there.
it('keeps the skill through an undo when the list comes late', async () => {
  resetSkillPhrasesForTests()
  await openQueued(CI, ['babysit-pr'])
  await type(' today')
  await act(async () => seedSkillPhrasesForTests(SKILLS))
  expect(lit()).toEqual([CI])
  await back()
  expect(editor().getText()).toBe(CI)
  expect(lit()).toEqual([CI])
  expect((await edited()).skills).toEqual(['babysit-pr'])
})

// Prevents: text that was pasted into a message goes to the judge once the
// message is opened again, whole or with one letter changed.
it('asks about nothing that stood in a message that waited', async () => {
  await openQueued(CI)
  await rest()
  await caretTo(5)
  await type('x')
  await rest()
  // Written anew in one go, as when a line is moved.
  await act(async () => {
    const { tr, doc } = editor().state
    const end = doc.content.size - 1
    editor().view.dispatch(tr.delete(1, end).insertText(CI, 1))
  })
  await rest()
  expect(sent()).toEqual([])
  await caretTo(CI.length + 1)
  await type('! Look at the login page')
  await rest()
  expect(sent()).toEqual(['Look at the login page'])
})

// Prevents: a sentence leaves the page after it was switched off, or after it
// was changed, because the judge's limits were still being read.
it.each<[string, (root: Root) => unknown]>([
  ['the switch is off', () => act(async () => saveSkillMeaningOn(false))],
  ['the phrases are off', () => act(async () => saveSkillPhrasesOn(false))],
  ['the chat has no judge', (root) => show(root, { judge: 'off' })],
  ['the chat is closed', (root) => close(root)],
  ['the sentence is another one', () => type(' with it')],
  [
    'a phrase is lit in it',
    async () => {
      await caretTo(1)
      await type('polish ')
    },
  ],
])('sends nothing once %s', async (_, change) => {
  let arrive = (_: object) => {}
  const usual = call.getMockImplementation()
  call.mockImplementation((id, payload) =>
    id === 'judge::models::list'
      ? new Promise((resolve) => (arrive = resolve))
      : usual?.(id, payload),
  )
  const log = vi.spyOn(console, 'warn').mockImplementation(() => {})
  const root = await open()
  await type(CI)
  await rest()
  expect(call.mock.lastCall?.[0]).toBe('judge::models::list')
  await change(root)
  await act(async () => arrive({ status: 'ok', models }))
  await pass(0)
  expect(sent()).toEqual([])
  expect(log).not.toHaveBeenCalled()
})

// Prevents: a sentence that was not sent counts as answered, for good.
it('asks later about a sentence that was held back', async () => {
  let arrive = () => {}
  registered.mockImplementationOnce(
    () => new Promise((resolve) => (arrive = () => resolve(true))),
  )
  await open()
  await type(CI)
  await rest()
  await act(async () => saveSkillMeaningOn(false))
  await act(async () => arrive())
  await act(async () => saveSkillMeaningOn(true))
  await type(' ')
  await rest()
  expect(sent()).toEqual([CI])
})

// Prevents: a rest before the list of skills is there is the only one, and the
// sentence never gets its offer.
it('waits for the list of skills, and asks then', async () => {
  resetSkillPhrasesForTests()
  await open()
  await type(CI)
  await rest()
  expect(registered).not.toHaveBeenCalled()
  await act(async () => seedSkillPhrasesForTests(SKILLS))
  await rest()
  expect(sent()).toEqual([CI])
  expect(lit()).toEqual([`${CI}?`])
})

// Prevents: a look at another chat before the list of skills is there, and the
// skill the message was sent with is gone.
it('keeps the skill through another chat when the list comes late', async () => {
  resetSkillPhrasesForTests()
  await close(await openQueued(CI, ['babysit-pr']))
  await open({ sessionId: 'a', initialText: CI })
  await act(async () => seedSkillPhrasesForTests(SKILLS))
  expect(lit()).toEqual([CI])
  expect((await send()).skills).toEqual(['babysit-pr'])
})

// Prevents: the old text is gone, and a new phrase of its skill goes along
// though nobody took that offer.
it('only offers a phrase once the message it went with is gone', async () => {
  resetSkillPhrasesForTests()
  await openQueued(CI, ['tidy'])
  await type(' Tidy up')
  await act(async () => {
    editor().view.dispatch(editor().state.tr.delete(1, CI.length + 2))
  })
  await act(async () => seedSkillPhrasesForTests(SKILLS))
  expect(lit()).toEqual(['Tidy up?'])
})

// Prevents: "As I said it" writes the sentence anew, and its skill is lost.
it.each(['', 'please '])(
  'stays taken in another wording, after "%s"',
  async (typed) => {
    says[typed + CI] = ['babysit-pr', 0.9]
    await open()
    await type(typed)
    const placed: PlacedWords[] = []
    await act(async () => {
      holdComposerPlace(field())?.insert(CI, {
        heard: CI,
        placed: (words) => placed.push(words),
      })
    })
    await rest()
    await press('Tab')
    expect(lit()).toEqual([typed + CI])
    const other = 'Say so once the CI is through'
    await act(async () => void placed[0].replace(other))
    expect(lit()).toEqual([typed + other])
    expect((await send()).skills).toEqual(['babysit-pr'])
  },
)

describe('an offer that was taken is for its sentence alone', () => {
  // Prevents: pasted words keep a skill that was taken for the person's own.
  it('and not for what is pasted into it', async () => {
    const pasted = ', he wrote,'
    await open()
    await type(CI)
    await rest()
    await press('Tab')
    await caretTo(5)
    await act(async () => {
      const event = Object.assign(
        new Event('paste', { bubbles: true, cancelable: true }),
        {
          clipboardData: {
            files: [],
            getData: (kind: string) => (kind === 'text/plain' ? pasted : ''),
          },
        },
      )
      field().dispatchEvent(event)
    })
    expect(lit()).toEqual(['tell', ' me when CI is done'])
    await act(async () => {
      const { tr, doc } = editor().state
      const end = doc.content.size - 1
      editor().view.dispatch(tr.delete(5 + pasted.length, end).delete(1, 5))
    })
    expect(editor().getText()).toBe(pasted)
    expect(lit()).toEqual([])
    expect((await send()).skills).toBeUndefined()
  })

  // Prevents: the sentence is deleted, and the next one that means the same
  // skill takes it along though nobody took that offer.
  it('ends with it, and a new sentence is a new offer', async () => {
    const first = 'Look at the login page! '
    await open()
    await type(first + CI)
    await rest()
    await press('Tab')
    expect(lit()).toEqual([CI])
    await act(async () => {
      const { tr, doc } = editor().state
      editor().view.dispatch(tr.delete(1 + first.length, doc.content.size - 1))
    })
    expect(lit()).toEqual([])
    await type(CI)
    await rest()
    expect(lit()).toEqual([`${CI}?`])
    expect((await send()).skills).toBeUndefined()
  })

  // Prevents: a skill taken at its phrase makes an offer elsewhere go along.
  it('and no phrase takes it', async () => {
    const nice = 'Make this code nice to read'
    says[nice] = ['tidy', 0.9]
    await open()
    await type(`Tidy up! ${nice}`)
    await rest()
    expect(lit()).toEqual(['Tidy up?', `${nice}?`])
    await caretTo(3)
    await press('Tab')
    // It goes along already: there is nothing left to offer.
    expect(lit()).toEqual(['Tidy up'])
    await act(async () => {
      editor().view.dispatch(editor().state.tr.delete(1, 10))
    })
    expect(lit()).toEqual([`${nice}?`])
    expect((await send()).skills).toBeUndefined()
  })

  it('and it takes no phrase', async () => {
    const nice = 'Make this code nice to read'
    says[nice] = ['tidy', 0.9]
    await open()
    await type(nice)
    await rest()
    await press('Tab')
    await type('. Tidy up')
    expect(lit()).toEqual([nice, 'Tidy up?'])
  })

  // Prevents: an offer taken in a waiting message is lost on the way out.
  it('and goes along with a message that waits', async () => {
    await openQueued('Look at it!')
    await type(` ${CI}`)
    await rest()
    await press('Tab')
    expect(lit()).toEqual([CI])
    expect((await edited()).skills).toEqual(['babysit-pr'])
  })
})
