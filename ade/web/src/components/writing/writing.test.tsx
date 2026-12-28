// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { type Revision, useWriting, type Written } from './use-writing'
import { WritingRow } from './WritingRow'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))
vi.mock('@/hooks/use-workers-changed', () => ({ useWorkersChanged: () => {} }))

const SCOPE = ['repo:ada/shop']
/** What the worker says about the kinds, with the models it may ask. */
const kinds = (asks?: string[] | null) =>
  call.mockResolvedValue({ kinds: [{ id: 'comment', asks }] })

let root: Root
let asked: (Revision | undefined)[]
let answer: { resolve(written: Written): void; reject(error: Error): void }
let set: { value: (text: string) => void; locked: (is: boolean) => void }
const submitted = vi.fn()

const write = (revision?: Revision) => {
  asked.push(revision)
  return new Promise<Written>((resolve, reject) => {
    answer = { resolve, reject }
  })
}

function Box() {
  const [value, setValue] = useState('')
  const [locked, setLocked] = useState(false)
  set = { value: setValue, locked: setLocked }
  const writing = useWriting({ value, onChange: setValue, locked, write })
  return (
    <form onSubmit={submitted}>
      <textarea
        value={value}
        onChange={(event) => setValue(event.target.value)}
      />
      <WritingRow writing={writing} kind="comment" scope={SCOPE} />
    </form>
  )
}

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
  await vi.waitFor(() => act(async () => expect(queries.isFetching()).toBe(0)))
}

it('writes when asked, says who, and never sends', async () => {
  expect(names()).toEqual(['Generate'])
  expect(page()).toContain('Goes to your Writing model')
  expect(asked).toEqual([])
  await press('Generate')
  expect(names()).toEqual(['Stop'])
  await say('A long answer.\r\nMore.')
  expect(box().value).toBe('A long answer.\nMore.')
  expect(names()).toEqual(['Try again', 'Shorter'])
  expect(page()).toContain('Written by')
  expect(document.activeElement).toBe(box())
  await press('Shorter')
  await say('An answer.')
  expect(asked).toEqual([
    undefined,
    { previous: 'A long answer.\nMore.', change: 'shorter' },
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
  await say('written again')
  await act(async () => set.value('written again, by me'))
  expect(names()).toEqual(['Generate', 'Restore draft'])
  expect(page()).toContain('Goes to your Writing model')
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
  await act(async () => set.locked(true))
  expect(button('Generate').disabled).toBe(true)
  await say('late')
  expect(box().value).toBe('mine')
})

it('keeps nothing of a text that was sent', async () => {
  await act(async () => set.value('mine'))
  await press('Generate')
  await say('written')
  await act(async () => set.locked(true))
  await act(async () => set.value(''))
  await act(async () => set.locked(false))
  expect(names()).toEqual(['Generate'])
})

it('says why nothing was written and leaves the text alone', async () => {
  await act(async () => set.value('mine'))
  await press('Generate')
  await act(async () => answer.reject(new Error('No model can write')))
  expect(box().value).toBe('mine')
  expect(document.querySelector('[role=alert]')?.textContent).toContain(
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

it.each([
  [null, 'Goes to your Writing model'],
  [[], 'No model can write right now'],
  [['a::one'], 'Goes to One'],
  [['a::one', 'b::two'], 'Goes to One, or to Two if One can’t write'],
  [
    ['a::one', 'b::two', 'c::three'],
    'Goes to One, or to Two or 1 more if One can’t write',
  ],
])(
  'says before the first press where the text goes: %j',
  async (asks, line) => {
    kinds(asks)
    await reopen()
    expect(page()).toContain(line)
    expect(call).toHaveBeenLastCalledWith('writing::kinds', { scope: SCOPE })
  },
)
