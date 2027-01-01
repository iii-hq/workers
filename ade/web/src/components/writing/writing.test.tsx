// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { settled } from '@/pages/Items/api/settled.fixtures'
import { type Ask, useWriting, type Written } from './use-writing'
import { type History, NO_HISTORY } from './versions'
import { WritingRow } from './WritingRow'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))
const changes = vi.hoisted(() => new Set<() => void>())
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async (_: string, __: object, tell: () => void) => {
    changes.add(tell)
    return () => changes.delete(tell)
  },
}))

const SCOPE = ['repo:ada/shop']
/** What the worker says about the kinds, with the models it may ask. */
const kinds = (asks?: string[] | null) =>
  call.mockResolvedValue({ kinds: [{ id: 'comment', asks }] })

let root: Root
let asked: Ask[]
let answer: { resolve(written: Written): void; reject(error: Error): void }
let set: { value: (text: string) => void; open: (is: boolean) => void }
let lock: (is: boolean) => void
const submitted = vi.fn()

const write = (ask: Ask) => {
  asked.push(ask)
  return new Promise<Written>((resolve, reject) => {
    answer = { resolve, reject }
  })
}

/** What another window has written, before this one has drawn it. */
let elsewhere: string | null
/** Whether the history is kept outside, like the text. */
let shared: boolean

function Box() {
  const [value, setValue] = useState('')
  const [history, setHistory] = useState<History>(NO_HISTORY)
  const [isOpen, setIsOpen] = useState(true)
  set = { value: setValue, open: setIsOpen }
  return isOpen ? (
    <Form
      value={value}
      setValue={setValue}
      history={history}
      setHistory={setHistory}
    />
  ) : null
}

function Form({
  value,
  setValue,
  history,
  setHistory,
}: {
  value: string
  setValue: (text: string) => void
  history: History
  setHistory: (history: History) => void
}) {
  const [locked, setLocked] = useState(false)
  lock = setLocked
  const writing = useWriting({
    value,
    onChange: setValue,
    read: () => elsewhere ?? value,
    locked,
    write,
    ...(shared && { history, onHistory: setHistory }),
  })
  return (
    <form onSubmit={submitted}>
      <textarea
        value={value}
        onChange={(event) => setValue(event.target.value)}
      />
      <WritingRow writing={writing} kind="comment" scope={scope} />
    </form>
  )
}

let scope: readonly string[] | null = SCOPE
const box = () => document.querySelector('textarea') as HTMLTextAreaElement
const names = () =>
  [...document.querySelectorAll('button')].map((node) => node.textContent)
const button = (name: string) => {
  const found = [...document.querySelectorAll('button')].find(
    (node) => node.textContent === name,
  )
  if (!found) throw new Error(`No button ${name}, only ${names()}`)
  return found
}
const press = (name: string) =>
  act(async () => {
    button(name).focus()
    button(name).click()
  })
const say = (text: string) =>
  act(async () => answer.resolve({ text, model: 'openai::gpt-6-luna' }))
const page = () => document.body.textContent ?? ''

beforeEach(async () => {
  asked = []
  elsewhere = null
  shared = false
  scope = SCOPE
  changes.clear()
  submitted.mockClear()
  call.mockReset()
  kinds()
  document.body.innerHTML = '<div></div>'
  root = createRoot(document.body.firstElementChild as Element)
  await open()
})
afterEach(() => act(async () => root.unmount()))

const open = async () => {
  const queries = new QueryClient()
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <Box />
      </QueryClientProvider>,
    ),
  )
  await settled(queries)
}

it('writes when asked, says who, and never sends', async () => {
  expect(names()).toEqual(['Generate'])
  expect(page()).toContain('Goes to the model your Writing settings lead to')
  expect(asked).toEqual([])
  await press('Generate')
  expect(names()).toEqual(['Stop'])
  await say('A long answer.\r\nMore.')
  expect(box().value).toBe('A long answer.\nMore.')
  expect(names()).toEqual(['Try again', 'Shorter'])
  expect(page()).toContain('Written by GPT-6 Luna (OpenAI)')
  expect(document.activeElement).toBe(box())
  await press('Shorter')
  await say('An answer.')
  expect(asked).toEqual([
    { own: '' },
    {
      own: '',
      revision: { previous: 'A long answer.\nMore.', change: 'shorter' },
    },
  ])
  expect(document.activeElement).toBe(box())
  await press('Undo')
  expect(box().value).toBe('A long answer.\nMore.')
  expect(submitted).not.toHaveBeenCalled()
})

it('gives back what was typed', async () => {
  await act(async () => set.value('my own words'))
  await press('Generate')
  await say('written')
  await press('Undo')
  expect(box().value).toBe('my own words')
  expect(names()).toEqual(['Generate'])
  expect(document.activeElement).toBe(box())
})

it('makes a changed text the person’s own, with the draft still there', async () => {
  await act(async () => set.value('my own words'))
  await press('Generate')
  await say('written')
  await press('Try again')
  expect(asked[1]?.own).toBe('my own words')
  await say('written again')
  await act(async () => set.value('written again, by me'))
  expect(names()).toEqual(['Generate', 'Restore draft'])
  expect(page()).toContain('Goes to the model your Writing settings lead to')
  await press('Restore draft')
  expect(box().value).toBe('my own words')
  await press('Restore draft')
  expect(box().value).toBe('written again, by me')
})

it('drops an answer once the text has changed, from another window too', async () => {
  await press('Generate')
  await act(async () => set.value('typed meanwhile'))
  await say('late')
  expect(box().value).toBe('typed meanwhile')
  expect(page()).toContain('has changed meanwhile')
})

it('drops an answer after Stop and while the text is sent', async () => {
  await press('Generate')
  await press('Stop')
  await say('late')
  expect(box().value).toBe('')
  await act(async () => set.value('mine'))
  await press('Generate')
  await act(async () => lock(true))
  expect(button('Generate').disabled).toBe(true)
  await say('late')
  expect(box().value).toBe('mine')
})

it('keeps nothing of a text that was sent', async () => {
  await act(async () => set.value('mine'))
  await press('Generate')
  await say('written')
  await act(async () => lock(true))
  await act(async () => set.value(''))
  await act(async () => lock(false))
  expect(names()).toEqual(['Generate'])
})

it('says why nothing was written and leaves the text alone', async () => {
  await act(async () => set.value('mine'))
  await press('Generate')
  await act(async () =>
    answer.reject(new Error('NO_MODEL: No model can write')),
  )
  expect(box().value).toBe('mine')
  expect(document.querySelector('[role=alert]')?.textContent).toBe(
    'No model can write',
  )
})

it('leaves the same words the person’s own', async () => {
  await act(async () => set.value('mine'))
  await press('Generate')
  await say('mine')
  expect(names()).toEqual(['Generate'])
})

const reopen = async () => {
  await act(async () => root.unmount())
  root = createRoot(document.body.firstElementChild as Element)
  await open()
}

it('has no row without a worker that writes', async () => {
  call.mockRejectedValue({ code: 'function_not_found', message: 'none' })
  await reopen()
  expect(names()).toEqual([])
})

it('drops an answer another window was faster than', async () => {
  await act(async () => set.value('mine'))
  await press('Generate')
  elsewhere = 'theirs'
  await say('late')
  expect(box().value).toBe('mine')
  expect(page()).toContain('has changed meanwhile')
})

it('keeps the way back while the box is closed, when it is kept with the text', async () => {
  shared = true
  await reopen()
  await act(async () => set.value('mine'))
  await press('Generate')
  await say('written')
  await act(async () => set.open(false))
  await act(async () => set.open(true))
  await vi.waitFor(() => act(async () => button('Undo')))
  await press('Undo')
  expect(box().value).toBe('mine')
})

it('keeps the way back when the worker goes away', async () => {
  await act(async () => set.value('mine'))
  await press('Generate')
  await say('written')
  call.mockRejectedValue({ code: 'function_not_found', message: 'none' })
  await act(async () => {
    for (const tell of changes) tell()
  })
  await vi.waitFor(() => act(async () => expect(names()).toEqual(['Undo'])))
  await press('Undo')
  expect(box().value).toBe('mine')
  expect(names()).toEqual([])
})

it('names nobody until the project is known, and keeps the focus', async () => {
  kinds(['openai::gpt-6-luna'])
  scope = null
  await reopen()
  const general = 'Goes to the model your Writing settings lead to'
  expect(page()).toContain(general)
  const generate = button('Generate')
  generate.focus()

  // The project is found, and its settings are read.
  let isRead = (_: object) => {}
  call.mockReturnValue(
    new Promise<object>((resolve) => {
      isRead = resolve
    }),
  )
  scope = SCOPE
  await act(async () => set.value('mine'))
  expect(call).toHaveBeenLastCalledWith('router::kinds', { scope: SCOPE })
  expect(page()).toContain(general)
  expect(document.activeElement).toBe(generate)
  await act(async () =>
    isRead({ kinds: [{ id: 'comment', asks: ['b::two'] }] }),
  )
  await vi.waitFor(() =>
    act(async () => expect(page()).toContain('Goes to Two (B)')),
  )
  expect(document.activeElement).toBe(generate)
})

it('stays, and keeps the focus, when a project’s settings can’t be read', async () => {
  kinds(['openai::gpt-6-luna'])
  scope = null
  await reopen()
  const generate = button('Generate')
  generate.focus()

  call.mockRejectedValue(new Error('timed out'))
  scope = SCOPE
  vi.useFakeTimers()
  try {
    await act(async () => set.value('mine'))
    // Past the tries a read has.
    await act(async () => vi.advanceTimersByTimeAsync(60_000))
  } finally {
    vi.useRealTimers()
  }
  expect(call.mock.calls.length).toBeGreaterThan(2)
  expect(page()).toContain('Goes to the model your Writing settings lead to')
  expect(document.activeElement).toBe(generate)
})

it.each([
  [null, 'Goes to the model your Writing settings lead to'],
  [[], 'No model can write right now'],
  [['openai-codex::codex/gpt-6-luna'], 'Goes to GPT-6 Luna (Codex)'],
  [
    ['openai-codex::codex/gpt-6-luna', 'openai::gpt-6-luna'],
    'Goes to GPT-6 Luna (Codex), or to GPT-6 Luna (OpenAI) if that one can’t write',
  ],
  [
    ['claude-code::claude-code/claude-haiku-5-5', 'b::two', 'c::three'],
    'Goes to Haiku 5.5 (Claude Code), or to Two (B) or 1 more if that one can’t write',
  ],
])(
  'says before the first press where the text goes: %j',
  async (asks, line) => {
    kinds(asks)
    await reopen()
    expect(page()).toContain(line)
    expect(call).toHaveBeenLastCalledWith('router::kinds', { scope: SCOPE })
  },
)
