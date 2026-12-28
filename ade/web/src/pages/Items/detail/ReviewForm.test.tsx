// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act as settle, useRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { ItemAction, ItemAnswer } from '../types'
import { act, answerWith, HEAD, NEWER, said } from './detail.fixtures'
import { REVIEW } from './drafts'
import {
  changeDrafts,
  type DraftComment,
  draftsKey,
  dropComments,
  readDrafts,
  setAnswer,
} from './files/review-drafts'
import { ItemActionsProvider } from './item-actions'
import { ReviewForm } from './ReviewForm'

const calls = vi.hoisted(() => ({ runAction: vi.fn() }))
vi.mock('../api/calls', async (original) => ({
  ...(await original<typeof import('../api/calls')>()),
  ...calls,
}))

const answer = answerWith({
  can: [
    act('review', {
      choices: [{ id: 'comment', name: 'Comment' }],
      needs: [
        {
          field: 'event',
          name: 'Verdict',
          required: true,
          values: ['comment'],
        },
        {
          field: 'comments',
          name: 'Comments',
          required: false,
          of: 'line_comments',
        },
      ],
    }),
  ],
})
const KEY = draftsKey('made-up', answer.item.id)
const draft = (id: string, head_sha = HEAD): DraftComment => ({
  id,
  body: id,
  on: { path: 'a.ts', new_line: 1, head_sha },
})
function Form() {
  const textarea = useRef<HTMLTextAreaElement>(null)
  return <ReviewForm textarea={textarea} onSent={() => {}} />
}

let root: Root
let queries: QueryClient
/** `after` is what reading it again shows. */
const show = (latest: ItemAnswer, after = latest) =>
  settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemActionsProvider
          worker="made-up"
          answer={latest}
          latest={latest}
          service="Harbor"
          me="mira"
          moved={null}
          readAgain={async () => after}
        >
          <Form />
        </ItemActionsProvider>
      </QueryClientProvider>,
    ),
  )

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  calls.runAction.mockReset().mockResolvedValue({})
  root = createRoot(document.body.appendChild(document.createElement('div')))
  changeDrafts(KEY, (drafts) => ({
    ...drafts,
    comments: [draft('one'), draft('two'), draft('old', NEWER)],
  }))
  queries = new QueryClient()
  await show(answer)
})
afterEach(async () => {
  await settle(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})
const send = () =>
  settle(async () =>
    document.querySelector<HTMLElement>('[type=submit]')?.click(),
  )
const bodies = () =>
  calls.runAction.mock.calls.map(([, { comments }]) =>
    comments.map(({ body }: DraftComment) => body),
  )

it('leaves what was written on another commit, and says so', async () => {
  expect(document.body.textContent).toContain('1 was written on an earlier')
  await send()
  expect(bodies()).toEqual([['one', 'two']])
  expect(readDrafts(KEY).comments.map(({ id }) => id)).toEqual(['old'])
})

/** Another window has the lock first, and sends some of them. */
const otherWindowSends = (ids: string[]) =>
  vi.stubGlobal('navigator', {
    ...navigator,
    locks: {
      request: async (
        _: string,
        __: object,
        work: (lock: object) => Promise<boolean>,
      ) => {
        dropComments(KEY, ids)
        return work({})
      },
    },
  })

it('doesn’t send again what another window has just sent', async () => {
  otherWindowSends(['one'])
  await send()
  expect(bodies()).toEqual([['two']])
})

it('doesn’t approve without the comments another window has sent', async () => {
  await settle(async () => setAnswer(KEY, REVIEW, 'Good'))
  otherWindowSends(['one', 'two'])
  await send()
  expect(calls.runAction).not.toHaveBeenCalled()
  expect(readDrafts(KEY).answers[REVIEW]).toBe('Good')
})

it('sends nothing when nothing is left', async () => {
  otherWindowSends(['one', 'two'])
  await send()
  expect(calls.runAction).not.toHaveBeenCalled()
})

/** An approval that takes a summary, but shows nowhere that it was given. */
const approve = act('approve', {
  needs: [{ field: 'body', name: 'Summary', required: false }],
})
const LOST = { code: 'timeout', message: 'No answer in 30 seconds.' }
const read = (seconds: number, can: ItemAction[], words = false) =>
  answerWith({
    can,
    read_at: new Date(Date.UTC(2027, 0, 1, 0, 0, seconds)).toISOString(),
    talk: words
      ? [said('mine', { body: { markup: 'markdown', value: 'Looks good' } })]
      : [],
  })
const write = () =>
  settle(async () => {
    changeDrafts(KEY, (drafts) => ({ ...drafts, comments: [] }))
    setAnswer(KEY, REVIEW, 'Looks good')
  })

it('doesn’t keep words that are there, though no answer came', async () => {
  calls.runAction.mockRejectedValue(LOST)
  await show(read(1, [approve]), read(2, [approve], true))
  await write()
  await send()
  expect(calls.runAction).toHaveBeenCalledTimes(1)
  expect(readDrafts(KEY).answers[REVIEW]).toBeUndefined()
  // The same words, written anew, are others.
  await write()
  await show(read(3, [approve], true))
  expect(readDrafts(KEY).answers[REVIEW]).toBe('Looks good')
})

it('drops them once a later reading shows them, and only then', async () => {
  calls.runAction.mockRejectedValue(LOST)
  await show(read(1, [approve]), read(2, [approve]))
  await write()
  await send()
  expect(readDrafts(KEY).answers[REVIEW]).toBe('Looks good')
  await show(read(3, [approve], true))
  expect(readDrafts(KEY).answers[REVIEW]).toBeUndefined()
  await write()
  await show(read(4, [approve], true))
  expect(readDrafts(KEY).answers[REVIEW]).toBe('Looks good')
})

it('sends no review with nothing in it', async () => {
  // This one takes no summary: what is typed would stay here.
  await write()
  expect(readDrafts(KEY).comments).toEqual([])
  await send()
  expect(calls.runAction).not.toHaveBeenCalled()
})

it('names what an approval leaves behind', async () => {
  await show(read(1, [act('approve')]))
  expect(document.body.textContent).toContain('your comments on lines')
  expect(document.body.textContent).not.toContain('your summary')
  await settle(async () => setAnswer(KEY, REVIEW, 'Looks good'))
  expect(document.body.textContent).toContain(
    'your summary and your comments on lines',
  )
})
