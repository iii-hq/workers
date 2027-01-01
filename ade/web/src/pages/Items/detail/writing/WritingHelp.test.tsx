// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act as settle } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { settled } from '../../api/settled.fixtures'
import type { ItemAnswer } from '../../types'
import { CommentForm } from '../CommentForm'
import { Description } from '../Description'
import { act, answerWith, said } from '../detail.fixtures'
import { COMMENT, clearDraft } from '../drafts'
import { DESCRIPTION, dropEdit } from '../edits'
import {
  changeDrafts,
  draftsKey,
  readDrafts,
  setAnswer,
} from '../files/review-drafts'
import { ItemActionsProvider } from '../item-actions'
import { alone } from '../writes'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async () => () => {},
}))
const readScope = vi.hoisted(() => vi.fn())
vi.mock('@/hooks/use-writing-scope', () => ({
  useWritingScope: () => ({ scope: ['repo:harbor/ferry'], readScope }),
}))

const KEY = draftsKey('made-up', answerWith().item.id)
let root: Root
let queries: QueryClient
/** What the worker is asked for, and what it writes. */
let asked: { name: string; input: Record<string, unknown> }[]
let writes: string[]

async function show(box: React.ReactNode, answer: ItemAnswer) {
  await settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <TooltipProvider>
          <ItemActionsProvider
            worker="made-up"
            answer={answer}
            latest={answer}
            service="Harbor"
            me="mira"
            moved={null}
            readAgain={async () => null}
          >
            {box}
          </ItemActionsProvider>
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  )
  await settled(queries)
}
const button = (name: string) =>
  [...document.querySelectorAll('button')].find(
    (one) => one.textContent === name || one.ariaLabel === name,
  )
const press = async (name: string) => {
  const one = button(name)
  if (!one) throw new Error(`no "${name}" in: ${document.body.textContent}`)
  await settle(async () => one.click())
  await settled(queries)
}
const setEdit = (text: string, from = '') =>
  changeDrafts(KEY, (drafts) => ({
    ...drafts,
    edits: { [DESCRIPTION]: { from, text } },
  }))
const box = () => document.querySelector('textarea')?.value

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  asked = []
  writes = []
  readScope.mockReset().mockResolvedValue(['project:p1', 'repo:harbor/ferry'])
  call.mockReset().mockImplementation(async (name, input) => {
    if (name === 'router::kinds') return { kinds: [] }
    asked.push({ name, input })
    return { text: writes.shift(), model: 'made-up::quill' }
  })
  queries = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await settle(async () => root.unmount())
  document.body.replaceChildren()
  queries.clear()
  vi.unstubAllGlobals()
})

const talked = () => answerWith({ can: [act('comment')], talk: [said('1')] })

it('writes into the kept draft, and what stood there goes with it', async () => {
  setAnswer(KEY, COMMENT, 'wait for table')
  writes = ['Please wait for the tide table.', 'Please wait.']
  await show(<CommentForm />, talked())
  await press('Generate')
  expect(asked).toMatchObject([
    {
      name: 'ade::texts::comment',
      input: { scope: ['project:p1', 'repo:harbor/ferry'] },
    },
  ])
  expect(JSON.parse(asked[0].input.text as string)).toMatchObject({
    conversation: [{ author: 'Mira Holt', text: 'Words of 1' }],
    my_words: 'wait for table',
  })
  expect(readDrafts(KEY).answers[COMMENT]).toBe(
    'Please wait for the tide table.',
  )

  // The way back outlives the box.
  await show(null, talked())
  await show(<CommentForm />, talked())
  await press('Undo')
  expect(box()).toBe('wait for table')

  await press('Generate')
  expect(readDrafts(KEY).written).toBeDefined()
  await settle(async () => clearDraft(KEY, COMMENT, box() ?? ''))
  expect(readDrafts(KEY)).toEqual({ comments: [], answers: {} })
})

it('sends nothing to a model when it can’t say which one is meant', async () => {
  readScope.mockRejectedValue(new Error('Nothing was sent to a model.'))
  await show(<CommentForm />, talked())
  await press('Generate')
  expect(asked).toEqual([])
  expect(document.querySelector('[role=alert]')?.textContent).toBe(
    'Nothing was sent to a model.',
  )
})

it('is not there without a worker that writes', async () => {
  call.mockRejectedValue({ code: 'function_not_found', message: '' })
  await show(<CommentForm />, talked())
  expect(box()).toBe('')
  expect(button('Generate')).toBeUndefined()
})

it('writes a description anew, whose words are nobody’s', async () => {
  const edit = act('edit', {
    needs: [{ field: 'body', name: 'Text', required: true, of: 'text' }],
  })
  // Their own too: others and bots can have changed it since.
  const theirs = answerWith(
    { can: [edit] },
    { author: { id: 'mira', name: 'Mira Holt' } },
  )
  writes = ['Read the plan\n\n## Summary\n- It reads', 'Read it\n\n- Reads']
  await show(<Description />, theirs)
  await press('Edit the description')
  await press('Generate')
  expect(asked[0].name).toBe('ade::texts::pull-request')
  const material = JSON.parse(asked[0].input.text as string)
  expect(material.current_text).toBe('It reads the plan.')
  expect(material).not.toHaveProperty('my_words')
  expect(box()).toBe('## Summary\n- It reads')

  await press('Shorter')
  expect(asked[1].input).toMatchObject({
    change: 'shorter',
    previous: 'Read the winter plan\n\n## Summary\n- It reads',
  })
  expect(box()).toBe('- Reads')
})

it.each([
  'It reads.\n\n<!-- summary by a bot -->',
  'See [the plan][1].\n\n[1]: https://code.example/plan',
  'It reads.\n\n[^1]: Nothing refers to it',
  '```ts title="plan"\nread()\n```',
  '| Tide |\n| --- |\n| high | and a bell |',
  '![Map](https://pictures.example/map.png "Of the harbour")',
])('writes nothing anew that would lose what nobody sees', async (value) => {
  const edit = act('edit', {
    needs: [{ field: 'body', name: 'Text', required: true, of: 'text' }],
  })
  const body = { markup: 'markdown', value }
  await show(<Description />, answerWith({ can: [edit], body }))
  await press('Edit the description')
  expect(box()).toBe(value)
  expect(button('Generate')).toBeUndefined()
  expect(document.body.textContent).toContain('They would be lost')
})

it('counts what is typed into an empty description as the person’s', async () => {
  const edit = act('edit', {
    needs: [{ field: 'body', name: 'Text', required: true, of: 'text' }],
  })
  setEdit('My bell rings twice')
  writes = ['The bell rings twice.']
  await show(
    <Description />,
    answerWith(
      { can: [edit], body: { markup: 'markdown', value: '' } },
      { kind: 'issue' },
    ),
  )
  await press('Generate')
  expect(asked[0].name).toBe('ade::texts::issue')
  expect(JSON.parse(asked[0].input.text as string).my_words).toBe(
    'My bell rings twice',
  )
})

it('knows a text that was there also after it was saved empty', async () => {
  const edit = act('edit', {
    needs: [{ field: 'body', name: 'Text', required: true, of: 'text' }],
  })
  setEdit('It reads the plan.', 'It reads the plan!')
  // The empty text that was sent arrives after the old one was put back.
  await settle(async () => dropEdit(KEY, DESCRIPTION, ''))
  expect(readDrafts(KEY).edits?.[DESCRIPTION]?.from).toBe('')
  writes = ['Title\n\nWritten']
  await show(<Description />, answerWith({ can: [edit] }))
  await press('Generate')
  const material = JSON.parse(asked[0].input.text as string)
  expect(material.current_text).toBe('It reads the plan.')
  expect(material).not.toHaveProperty('my_words')
})

it('gives an emptied box its text back, until it is sent or thrown away', async () => {
  setAnswer(KEY, COMMENT, 'wait for table')
  writes = ['Please wait.']
  await show(<CommentForm />, talked())
  await press('Generate')
  await settle(async () => setAnswer(KEY, COMMENT, ''))
  // Something else on the item was sent meanwhile.
  let end = () => {}
  const sent = new Promise<void>((done) => {
    end = done
  })
  await settle(async () => void alone(KEY, act('resolve'), () => sent))
  await settle(async () => end())
  await press('Restore draft')
  expect(box()).toBe('wait for table')

  await settle(async () => clearDraft(KEY, COMMENT, 'wait for table'))
  expect(button('Restore draft')).toBeUndefined()
  expect(readDrafts(KEY).written).toBeUndefined()
})

it('keeps what was changed in a text that goes back to where it began', async () => {
  const edit = act('edit', {
    needs: [{ field: 'body', name: 'Text', required: true, of: 'text' }],
  })
  const answer = answerWith({ can: [edit] })
  writes = ['Title\n\nWritten']
  await show(<Description />, answer)
  await press('Edit the description')
  await press('Generate')
  await settle(async () =>
    setEdit('Written, and changed', 'It reads the plan.'),
  )
  await press('Restore draft')
  expect(box()).toBe('It reads the plan.')
  await press('Restore draft')
  expect(box()).toBe('Written, and changed')
  await press('Cancel')
  expect(readDrafts(KEY)).toEqual({ comments: [], answers: {} })
})
