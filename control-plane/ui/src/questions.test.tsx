// @vitest-environment jsdom
// D-280: several questions of one request are answered where they are seen, one at a time, and sent together.
import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type InputHTMLAttributes, type ReactNode, type Ref } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AttentionItem } from './types'

vi.mock('@iii-dev/console-ui', () => {
  const none = () => null
  const button = ({ acts: _, variant: _v, size: _s, label, ...p }: ButtonHTMLAttributes<HTMLButtonElement> & { acts?: boolean; variant?: string; size?: string; label?: string }) => <button aria-label={label} {...p} />
  const input = ({ onChange, ...p }: Omit<InputHTMLAttributes<HTMLInputElement>, 'onChange'> & { onChange: (v: string) => void; ref?: Ref<HTMLInputElement> }) => <input {...p} onChange={(e) => onChange(e.target.value)} />
  const plain = ({ children }: { children?: ReactNode }) => <span>{children}</span>
  return { Chip: plain, DropdownMenu: plain, DropdownMenuTrigger: plain, DropdownMenuContent: plain, DropdownMenuLabel: plain, DropdownMenuSeparator: none, Kbd: plain, Skeleton: none, Badge: plain, Button: button, IconButton: button, Input: input, StatusPanel: ({ headline, detail }: { headline: string; detail: string }) => <p role="alert">{`${headline}. ${detail}`}</p>, Switch: none, DropdownMenuItem: button, Dialog: plain, DialogContent: plain, DialogTitle: plain, DialogDescription: plain, Eyebrow: plain, useConfirm: () => ({ confirm: async () => true, dialog: null }) }
})
vi.mock('./messages', () => ({ MessageRow: () => null }))
import { createCardRenderer } from './chat-slots'
import { phoneButtons, rowButtons } from './first'
import type { QueueEntry } from './model'
import { type NeedsHandlers, NeedsYouRow } from './needsyou'
import { answersOfAll, forget, type Given, leftFrom, NOTHING, pick, pickOwn, said, splitQuestion, under, write as written } from './questions'
import { QueueCard } from './queue'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const questions = [
  { header: 'Health route', question: 'Should I add a /health route? app.py answers only /total.', options: [{ label: 'Add /health', description: 'One small route.' }, { label: 'Use /total' }] },
  { header: 'Environments', question: 'Which ones?', multiple: true, options: [{ label: 'production' }, { label: 'staging' }] },
  { header: 'TLS', question: 'Use TLS?', free_text: false, options: [{ label: 'Yes' }, { label: 'No' }] },
  { header: 'PR title', question: 'What should the pull request be called?' },
]
const { process } = globalThis as unknown as { process: { cwd(): string; getBuiltinModule(n: string): { readFileSync(p: string, e: string): string } } }
const css = process.getBuiltinModule('node:fs').readFileSync(`${process.cwd()}/styles.css`, 'utf8')
const itemOf = (asked: typeof questions) =>
  ({
    id: 'q', activity_id: 'a', project_id: 'p', source: 'harness', kind: 'question', severity: 'warning', title: 'Agent session has a question', state: 'open', created_at: 900_000, name: 'Fix #1 · production', activity_kind: 'agent.session', waits: true,
    description: `${asked.length} questions: Health route, Environments and more`,
    actions: [{ id: 'answer', label: 'Answer', input: { type: 'questions', questions: asked } }, { id: 'dismiss', label: 'Dismiss' }],
  }) as unknown as AttentionItem

describe('the answers', () => {
  const given = (over: Partial<Given>): Given => ({ ...NOTHING, ...over })
  it('are one for each, in order: an option, a list, the own words, or null', () => {
    const all = [given({ picked: ['Add /health'] }), given({ picked: ['staging'], own: true, text: ' the demo ' }), given({ skipped: true, picked: ['Yes'] }), given({ text: 'Add a health check' })]
    expect(answersOfAll(questions, all)).toEqual({ answers: ['Add /health', ['staging', 'the demo'], null, 'Add a health check'] })
    expect(questions.map((q, i) => said(q, all[i]))).toEqual(['Add /health', 'staging, the demo', 'Skipped', 'Add a health check'])
  })
  it('of a single choice take the place of each other, and what was written waits', () => {
    const own = { ...pickOwn(questions[0], pick(questions[0], NOTHING, 'Add /health')), text: 'Neither' }
    expect(said(questions[0], own)).toBe('Neither')
    const back = pick(questions[0], own, 'Use /total')
    expect([said(questions[0], back), back.text]).toEqual(['Use /total', 'Neither'])
  })
  it('of several choices add up, in the order they were offered', () => {
    const both = pick(questions[1], pick(questions[1], NOTHING, 'staging'), 'production')
    expect(said(questions[1], both)).toBe('production, staging')
    expect(said(questions[1], pick(questions[1], both, 'staging'))).toBe('production')
  })
  it('in the own words are chosen by writing them', () => {
    const one = written(questions[0], pick(questions[0], NOTHING, 'Add /health'), 'Neither')
    expect([one.own, said(questions[0], one)]).toEqual([true, 'Neither'])
    expect(said(questions[1], written(questions[1], pick(questions[1], NOTHING, 'staging'), 'the demo'))).toBe('staging, the demo')
  })
  it('that miss come after the open one, and around', () => {
    const some = [NOTHING, given({ skipped: true }), NOTHING, NOTHING]
    expect(leftFrom(questions, some, 2)).toEqual([3, 0])
  })
  it('the sentence that asks leads', () => {
    expect(splitQuestion(questions[0].question)).toEqual({ lead: 'Should I add a /health route?', detail: 'app.py answers only /total.' })
    expect(splitQuestion('Pick one.')).toEqual({ lead: 'Pick one.', detail: '' })
    expect(questions.map((q) => under(q, NOTHING))).toEqual(['app.py answers only /total.', 'Choose any that apply.', '', ''])
    expect(under({ ...questions[0], multiple: true }, NOTHING)).toBe('app.py answers only /total. Choose any that apply.')
    expect(under(questions[0], given({ skipped: true }))).toBe('Skipped: the agent decides this one.')
  })
})

describe('a request with several questions', () => {
  let root: Root
  let box: HTMLElement
  let sent: { fn: string; input: { action_id?: string; input?: unknown } }[]
  let settle: (value: unknown) => void
  const handlers = {
    host: { iii: { call: (fn: string, input: never) => (sent.push({ fn, input }), new Promise((resolve) => (settle = resolve))), addConnectionStateListener: () => () => undefined } } as unknown as Host,
    projectName: () => 'Project X',
    onChanged: () => undefined,
  } as unknown as NeedsHandlers
  const entry = (item: AttentionItem) => ({ item, activity: null, tone: 'wait', pin: 1 }) as unknown as QueueEntry
  const draw = (item: AttentionItem, phone = false) => act(async () => root.render(<NeedsYouRow entry={entry(item)} handlers={handlers} narrow={phone} now={1_000_000} step={null} onActing={() => undefined} />))
  const button = (name: string) => [...box.querySelectorAll('button')].find((b) => (b.getAttribute('aria-label') ?? b.textContent) === name)
  const press = async (name: string) => {
    expect(button(name), name).toBeDefined()
    await act(async () => {
      button(name)?.focus()
      button(name)?.click()
    })
  }
  const choose = (label: string) => act(async () => [...box.querySelectorAll('label')].find((l) => l.querySelector('b')?.textContent === label)?.querySelector('input')?.click())
  const own = () => box.querySelector<HTMLInputElement>('input[aria-label$="our own answer"]')
  const write = (text: string) =>
    act(async () => {
      const field = own() as HTMLInputElement
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(field, text)
      field.dispatchEvent(new Event('input', { bubbles: true }))
    })
  /** The whole of it is heard: which one it is, and the question. */
  const title = () => box.querySelector('legend')?.textContent
  const detail = () => box.querySelector('.cp-qs-d')?.textContent
  const row = () => box.querySelector('.cp-wk-what')?.textContent

  beforeEach(() => {
    forget('q')
    sent = []
    box = document.body.appendChild(document.createElement('div'))
    root = createRoot(box)
  })
  afterEach(() => {
    act(() => root.unmount())
    box.remove()
  })

  it('has one Answer in its row, and no choice of the first question', async () => {
    const item = itemOf(questions)
    expect(rowButtons(item).map((b) => [b.label, b.input])).toEqual([['Answer', undefined]])
    expect(phoneButtons(item).map((b) => b.label)).toEqual(['Answer'])
    for (const phone of [false, true]) {
      await draw(item, phone)
      expect(box.textContent).toContain('asks 4 questions: Health route, Environments and more')
      expect(box.querySelector('q')).toBeNull()
      expect(button('Answer')?.getAttribute('aria-expanded')).toBe('false')
      expect(button('Add /health')).toBeUndefined()
    }
  })

  it('in a narrow place says its project, one question wraps, and no button covers the age (D-290)', async () => {
    const one = { ...itemOf(questions), title: 'Which language should the site use?', actions: [{ id: 'answer', label: 'Answer', input: { type: 'choice', options: ['English', 'Portuguese'] } }] } as unknown as AttentionItem
    for (const item of [itemOf(questions), one]) {
      await draw(item, true)
      expect([...box.querySelectorAll('.cp-wk-need-x1 > *')].map((e) => e.textContent).slice(0, 2)).toEqual(['Fix #1 · production', 'Project X'])
      expect(box.querySelector('.cp-wk-need')?.classList.contains('is-one')).toBe(item === one)
    }
    // The age stays on the line of the project or goes: alone, it takes no line.
    expect(css).toMatch(/\.cp-wk-need-x1\.is-in \{[^}]*flex-wrap: wrap;/)
    expect(css).toMatch(/\.cp-wk-need-p \+ span \{[^}]*height: 0;/)
    expect(css).toMatch(/\.is-one :is\([^{]*\{[^}]*-webkit-line-clamp: 2; white-space: normal;/)
    // The buttons take the room they need, so nothing is under them.
    expect(css).toMatch(/\] \.cp-wk-need-a \{[^}]* min-width: 252px;/)
  })

  it('in a narrow place names the open question, and the other one only of two and when it fits (D-291)', async () => {
    for (const [n, many] of [[2, false], [3, true], [4, true]] as const) {
      await act(async () => root.render(null))
      await draw(itemOf(questions.slice(0, n)), true)
      await press('Answer')
      expect(box.querySelector('.cp-qs nav')?.classList.contains('is-many'), `${n}`).toBe(many)
    }
    const narrow = /@container cp-qs \(max-width: 639px\) \{[\s\S]*?\n\}/.exec(css)?.[0] ?? ''
    expect(narrow).toMatch(/nav\.is-many button:not\(\[aria-current\]\) \.cp-qs-h \{ display: none; \}/)
    expect(narrow).toMatch(/nav button\[aria-current\] \{ min-width: max-content; \}/)
    // The number fills the height of the button, so a name that wraps is out of it, never cut.
    expect(narrow).toMatch(/nav button:not\(\[aria-current\]\) \{ flex-wrap: wrap;[^}]*overflow: hidden; \}/)
    expect(narrow).toMatch(/nav button:not\(\[aria-current\]\) \.cp-qs-n \{ margin-block: 12px; \}/)
  })

  it('is answered one at a time and sent together', async () => {
    await draw(itemOf(questions))
    await press('Answer')
    // The focus goes to the first with no answer, and choosing never leaves it.
    expect(document.activeElement?.textContent).toBe('Question 1 of 4. Should I add a /health route?')
    expect(detail()).toBe('app.py answers only /total.')
    // Their names are in view: the row does not say them again.
    expect(row()).toBe('asks 4 questions')
    await choose('Add /health')
    expect(title()).toBe('Question 1 of 4. Should I add a /health route?')
    expect(button('Question 1 of 4, Health route, answered: Add /health')?.getAttribute('aria-current')).toBe('step')
    await press('Next')
    expect(document.activeElement?.textContent).toBe('Question 2 of 4. Which ones?')
    expect(detail()).toBe('Choose any that apply.')
    await choose('staging')
    await choose('production')
    await press('Next')
    // One that takes only its options offers nothing else.
    expect(own()).toBeNull()
    await press('Skip')
    expect(detail()).toBe('Skipped: the agent decides this one.')
    expect(button('Answer instead')).toBeDefined()
    expect([...box.querySelectorAll('input')].every((i) => i.disabled)).toBe(true)
    await press('Next')
    expect(title()).toBe('Question 4 of 4. What should the pull request be called?')
    expect(own()?.placeholder).toBe('Type your own answer')
    expect(button('Send 4 answers')?.disabled).toBe(true)
    await write('Add a health check')
    expect(sent).toEqual([])
    // Enter in the own words is the button.
    await act(async () => own()?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })))
    expect(sent).toEqual([{ fn: 'control-plane::attention::respond', input: { item_id: 'q', action_id: 'answer', input: { answers: ['Add /health', ['production', 'staging'], null, 'Add a health check'] } } }])
    expect(button('Sending…')?.disabled).toBe(true)
    await act(async () => settle({ status: 'completed' }))
    expect(box.querySelector('.cp-qs')).toBeNull()
    expect(row()).toBe('an agent is on it')
    expect(box.textContent).toContain('Answered')
    expect(document.activeElement?.getAttribute('data-key')).toBe('need:q')
  })

  it('put away, keeps what was answered and says it was not sent', async () => {
    await draw(itemOf(questions.slice(0, 2)))
    await press('Answer')
    await choose('Use /total')
    await press('Collapse')
    expect(box.querySelector('.cp-qs')).toBeNull()
    expect(document.activeElement).toBe(button('Answer'))
    expect(box.textContent).toContain('1 of 2 answered, not sent')
    // Drawn again, in another tab of the page, it is still there; it opens at the one that misses.
    await act(async () => root.render(null))
    await draw(itemOf(questions.slice(0, 2)), true)
    expect(box.textContent).toContain('1 of 2 answered, not sent')
    await press('Answer')
    expect(title()).toBe('Question 2 of 2. Which ones?')
    await press('Question 1 of 2, Health route, answered: Use /total')
    expect(title()).toBe('Question 1 of 2. Should I add a /health route?')
    expect(button('Next')).toBeDefined()
  })

  it('not taken, says why and keeps the answers', async () => {
    await draw(itemOf(questions.slice(0, 2)))
    await press('Answer')
    await choose('Use /total')
    await press('Next')
    await choose('staging')
    await press('Send 2 answers')
    await act(async () => settle({ status: 'refused', message: 'The harness is not connected.' }))
    expect(box.querySelector('[role=alert]')?.textContent).toBe('Not sent: The harness is not connected.')
    expect(button('Send 2 answers')?.disabled).toBe(false)
    expect(button('Question 1 of 2, Health route, answered: Use /total')).toBeDefined()
  })

  /** The three places that answer: the row, the card of Attention and the card of the chat. */
  const places = (item: AttentionItem, call: (input: never) => Promise<unknown>) => {
    const host = { iii: { call: (fn: string, input: never) => (fn.endsWith('::respond') ? call(input) : Promise.resolve({})), addConnectionStateListener: () => () => undefined } } as unknown as Host
    const here = { ...handlers, host }
    return [
      <NeedsYouRow key="row" entry={entry(item)} handlers={here} narrow={false} now={1_000_000} step={null} onActing={() => undefined} />,
      <QueueCard key="card" entry={entry(item)} big={false} handlers={here} />,
      <div key="chat">{createCardRenderer(host).tryRender({ functionId: 'control-plane::attention::list', input: {}, output: { items: [item] } } as unknown as FunctionCallMessage)}</div>,
    ]
  }
  const sendBoth = async () => {
    await press('Answer')
    if (!button('Send 2 answers')) {
      await choose('Use /total')
      await press('Next')
      await choose('staging')
    }
    await press('Send 2 answers')
  }
  const problem = () => box.querySelector('[role=alert], .is-alert, .cp-co-nprob')?.textContent
  const away = { code: 'provider_unavailable', message: 'The worker that raised this item is not connected.' }

  it('that surely did not reach the agent, says so and why, and can be sent again', async () => {
    for (const surface of places(itemOf(questions.slice(0, 2)), () => Promise.reject(away))) {
      await act(async () => root.render(surface))
      await sendBoth()
      expect(problem()).toBe('Not sent: this agent is offline.')
      expect(button('Send 2 answers')?.disabled).toBe(false)
      expect(button('Question 1 of 2, Health route, answered: Use /total')).toBeDefined()
    }
  })

  it('of one question or an approval, says the same', async () => {
    const one = { ...itemOf(questions), title: 'Which one?', actions: [{ id: 'answer', label: 'Answer', input: { type: 'choice', options: ['English'] } }] } as unknown as AttentionItem
    const approval = { ...itemOf(questions), kind: 'approval', actions: [{ id: 'approve', label: 'Approve' }, { id: 'deny', label: 'Deny' }] } as unknown as AttentionItem
    for (const [item, name] of [[one, 'English'], [approval, 'Approve']] as const) {
      for (const surface of places(item, () => Promise.reject(away))) {
        await act(async () => root.render(surface))
        if (!button(name)) await press('Answer')
        await press(name)
        expect(problem()).toContain('Not sent: this agent is offline.')
      }
    }
  })

  it('with no word from the machine, never says that it was not sent', async () => {
    const late = { status: 'refused', reason: 'no_answer', message: 'The machine did not respond in time: your answer may or may not have counted. If this stays open, try again.' }
    for (const call of [() => Promise.reject({ code: 'timeout' }), () => Promise.resolve(late)]) {
      for (const surface of places(itemOf(questions.slice(0, 2)), call)) {
        await act(async () => root.render(surface))
        await sendBoth()
        expect(problem()).toContain('may or may not have counted')
        expect(problem()).not.toContain('Not sent')
      }
    }
    // Neither do the words over it.
    const text = { ...itemOf(questions), title: 'Which one?', actions: [{ id: 'answer', label: 'Answer', input: { type: 'choice', options: ['English'] } }] } as unknown as AttentionItem
    await act(async () => root.render(places(text, () => Promise.resolve(late))[1]))
    await press('Answer')
    await press('English')
    expect(problem()).toMatch(/^The answer may not have gone through\./)
  })

  const leaveBoth = async () => {
    await press('Answer')
    if (!button('Let the agent decide')) {
      await press('Skip')
      await press('Next')
      await press('Skip')
    }
    await press('Let the agent decide')
  }

  it('all left to the agent, is an answer, and the agent hears it (D-293)', async () => {
    for (const [at, name] of ['row', 'card', 'chat'].entries()) {
      const surface = places(itemOf(questions.slice(0, 2)), async (input) => {
        sent.push({ fn: name, input })
        return { status: 'completed' }
      })[at]
      await act(async () => root.render(surface))
      await leaveBoth()
      expect(sent.splice(0)).toEqual([{ fn: name, input: { item_id: 'q', action_id: 'answer', input: { answers: [null, null] } } }])
      if (name === 'card') continue
      expect(box.textContent, name).toContain('Left to the agent')
      expect(box.textContent, name).not.toMatch(/Answered|Skipped|Dismissed/)
      if (name === 'row') expect(row()).toBe('an agent is on it')
    }
  })

  it('all left to the agent and not taken, says why like any answer, and can be sent again', async () => {
    for (const surface of places(itemOf(questions.slice(0, 2)), () => Promise.reject(away))) {
      await act(async () => root.render(surface))
      await leaveBoth()
      expect(problem()).toBe('Not sent: this agent is offline.')
      expect(button('Let the agent decide')?.disabled).toBe(false)
    }
  })

  it('says in Attention how many they are and their names, not the first of them (D-296)', async () => {
    const item = { ...itemOf(questions), title: 'Should I add a /health route?' }
    await act(async () => root.render(<QueueCard entry={entry(item)} big={false} handlers={handlers} />))
    expect(box.querySelector('.cp-ui-qn')?.textContent).toBe('4 questions: Health route, Environments and more')
    expect(box.textContent).not.toContain('Should I add a /health route?')
    await press('Answer')
    // Over them, whose they are; each question is said once.
    expect(box.textContent).toContain('Fix #1 · production4 questions')
    expect(box.textContent?.split('Should I add a /health route?')).toHaveLength(2)
    const one = { ...item, actions: [{ id: 'answer', label: 'Answer', input: { type: 'text' } }] } as unknown as AttentionItem
    await act(async () => root.render(<QueueCard key="one" entry={entry(one)} big={false} handlers={handlers} />))
    expect(box.querySelector('.cp-ui-qn')?.textContent).toBe('Should I add a /health route?')
  })

  it('is answered the same way in Attention', async () => {
    await act(async () => root.render(<QueueCard entry={entry(itemOf(questions.slice(0, 2)))} big={false} handlers={handlers} />))
    await press('Answer')
    // The card says their names; over the questions they are not said again.
    expect(box.textContent?.split('Environments and more')).toHaveLength(2)
    // Something else is the field itself: writing in it marks it.
    expect(own()?.placeholder).toBe('Something else')
    await choose('Add /health')
    await write('/status')
    expect(box.querySelector<HTMLInputElement>('input[aria-label="Something else"]')?.checked).toBe(true)
    await press('Next')
    await choose('production')
    await press('Send 2 answers')
    expect(sent[0].input).toEqual({ item_id: 'q', action_id: 'answer', input: { answers: ['/status', ['production']] } })
  })
})
