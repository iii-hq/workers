// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act as settle } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { threadsKey } from '../api/queries'
import type { ItemAnswer } from '../types'
import { act, answerWith, said } from './detail.fixtures'
import { COMMENT, useDraft } from './drafts'
import { useEarlierTalk } from './earlier-talk'
import { draftsKey, keyOf, readDrafts, setAnswer } from './files/review-drafts'
import { ItemActionsProvider, useItemActions } from './item-actions'
import { addOpen } from './open-writes'
import { beforeOf, NOTE } from './said-since'
import { alone } from './writes'

const calls = vi.hoisted(() => ({ runAction: vi.fn(), callWorker: vi.fn() }))
vi.mock('../api/calls', async (original) => ({
  ...(await original<typeof import('../api/calls')>()),
  ...calls,
}))

const comment = act('comment')
const KEY = draftsKey('made-up', answerWith().item.id)
const LOST = { code: 'timeout', message: 'No answer in 30 seconds.' }

function Box() {
  const { run, ask, outcomes, busy } = useItemActions()
  const [text, setText] = useDraft(KEY, COMMENT)
  const done = () => setText('')
  return (
    <>
      <button
        type="button"
        onClick={() => void run(comment, { body: text }, undefined, done)}
      >
        send
      </button>
      <button
        type="button"
        onClick={() =>
          ask({ action: act('close', { asks: true }), filled: {} })
        }
      >
        close it
      </button>
      <button
        type="button"
        onClick={() =>
          ask({
            action: act('close', {
              asks: true,
              needs: [{ field: NOTE, name: 'Comment', required: false }],
            }),
            filled: { [NOTE]: text },
            still: () =>
              readDrafts(KEY).answers[COMMENT] === text ? {} : null,
            onDone: done,
          })
        }
      >
        close with it
      </button>
      <button
        type="button"
        onClick={() =>
          ask({
            action: act('close', {
              asks: true,
              needs: [{ field: NOTE, name: 'Comment', required: false }],
            }),
            filled: {},
          })
        }
      >
        close from the menu
      </button>
      <button
        type="button"
        onClick={() =>
          ask({
            action: act('approve', {
              asks: true,
              needs: [{ field: 'body', name: 'Summary', required: false }],
            }),
            filled: { body: text },
          })
        }
      >
        approve with it
      </button>
      <output>
        {busy ? 'on its way' : outcomes.map(({ text }) => text).join(' | ')}
      </output>
    </>
  )
}

let root: Root
let queries: QueryClient
let now: ItemAnswer
let readings = 0
/** Each is a new reading, unless it is said to be an old one. */
async function show(answer: ItemAnswer, read_at?: string) {
  readings += 1
  const latest = {
    ...answer,
    read_at:
      read_at ?? new Date(Date.UTC(2027, 0, 1, 0, 0, readings)).toISOString(),
  }
  now = latest
  await settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemActionsProvider
          worker="made-up"
          answer={latest}
          latest={latest}
          service="Harbor"
          me="mira"
          moved={null}
          readAgain={async () => now}
        >
          <Box />
        </ItemActionsProvider>
      </QueryClientProvider>,
    ),
  )
}
const press = (name: string) =>
  settle(async () => {
    const all = [...document.querySelectorAll('button')]
    all
      .filter((node) => node.textContent === name)
      .at(-1)
      ?.click()
  })
const shown = () => document.querySelector('output')?.textContent

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  calls.runAction.mockReset().mockResolvedValue({})
  queries = new QueryClient()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await settle(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('lets no second write in while one is on its way, from wherever', async () => {
  let end = () => {}
  calls.runAction.mockReturnValue(
    new Promise<void>((resolve) => {
      end = resolve
    }),
  )
  await show(answerWith())
  await press('send')
  expect(shown()).toBe('on its way')
  const other = vi.fn(async () => {})
  expect(await alone(KEY, comment, other)).toBe(false)
  expect(other).not.toHaveBeenCalled()
  await settle(async () => end())
  expect(await alone(KEY, comment, other)).toBe(true)
})

it('still says what became of it after another item was open', async () => {
  let fail = (_: unknown) => {}
  calls.runAction.mockReturnValue(
    new Promise((_, reject) => {
      fail = reject
    }),
  )
  await show(answerWith())
  await settle(async () => setAnswer(KEY, COMMENT, 'Looks right'))
  await press('send')
  await settle(async () => root.render(null))
  await settle(async () => fail(LOST))
  await show(now)
  expect(shown()).toContain('may have been done')
  expect(readDrafts(KEY).answers[COMMENT]).toBe('Looks right')

  // It arrived after all: the box is emptied, so it can't go out twice.
  const body = { markup: 'markdown', value: 'Looks right' }
  await show(answerWith({ talk: [said('mine', { body })] }))
  expect(readDrafts(KEY).answers[COMMENT]).toBeUndefined()
})

const submit = () =>
  settle(async () =>
    document.querySelector<HTMLElement>('[type=submit]')?.click(),
  )
const closed = { state: { category: 'closed' as const } }
const mine = (more = {}) =>
  said('mine', { body: { markup: 'markdown', value: 'Not needed' }, ...more })

it('asks no second time while nobody knows, and says what became of it', async () => {
  calls.runAction.mockRejectedValue(LOST)
  await show(answerWith())
  await press('close it')
  await submit()
  expect(document.querySelector('[role=dialog]')).toBeNull()
  expect(shown()).toContain('may have been done')
  // Another write doesn't make it forgotten.
  calls.runAction.mockResolvedValue({})
  await press('send')
  expect(shown()).toContain('may have been done')
  await show(answerWith({}, closed))
  expect(shown()).toContain('It is closed.')
  expect(shown()).not.toContain('may have been done')
})

it('keeps or drops a comment by what a late reading shows of it', async () => {
  calls.runAction.mockRejectedValue(LOST)
  const comes = async (later: ItemAnswer) => {
    await show(answerWith())
    await settle(async () => setAnswer(KEY, COMMENT, 'Not needed'))
    await press('close with it')
    await submit()
    await show(later)
    return readDrafts(KEY).answers[COMMENT]
  }
  // Closed, but nobody sees the comment yet: it isn't thrown away.
  expect(await comes(answerWith({}, closed))).toBe('Not needed')
  expect(shown()).toContain("comment doesn't show here yet")
  await show(answerWith({ talk: [mine()] }, closed))
  expect(readDrafts(KEY).answers[COMMENT]).toBeUndefined()
  expect(shown()).not.toContain('yet')
  // The comment is there, though it isn't closed: it isn't offered again.
  expect(await comes(answerWith({ talk: [mine()] }))).toBeUndefined()
  expect(shown()).toContain('The comment is posted')
})

it('knows after a reload that a comment may have gone out', async () => {
  // What a window leaves behind that is closed in the middle of it.
  await show(answerWith())
  const before = beforeOf(answerWith())
  await settle(async () => {
    setAnswer(KEY, COMMENT, 'Not needed any')
    addOpen(KEY, {
      id: 'left',
      at: Date.now(),
      action: act('close'),
      extra: { [NOTE]: 'Not needed' },
      before,
      // Changed in the dialog before it was sent.
      from: { filled: { [NOTE]: 'Not needed any' } },
      since: before.read_at,
    })
  })
  expect(shown()).toContain('may have been done')
  expect(readDrafts(KEY).answers[COMMENT]).toBe('Not needed')
  await show(answerWith({ talk: [mine()] }, closed))
  expect(shown()).toContain('It is closed.')
  expect(readDrafts(KEY).answers[COMMENT]).toBeUndefined()
})

it('takes sent words out from below others in the box', async () => {
  calls.runAction.mockRejectedValueOnce(LOST)
  await show(answerWith())
  await settle(async () => setAnswer(KEY, COMMENT, 'Begun'))
  // From the menu: the dialog doesn't start with what is in the box.
  await press('close from the menu')
  await type('Not needed')
  await submit()
  expect(readDrafts(KEY).answers[COMMENT]).toBe('Begun\n\nNot needed')
  await show(answerWith({ talk: [mine()] }, closed))
  expect(readDrafts(KEY).answers[COMMENT]).toBe('Begun')
})

it('finds an answer in a thread that only the code tab has', async () => {
  const thread = (replies: ItemAnswer['talk'] = []) =>
    said('old', { kind: 'thread', replies })
  const code = (read_at: string, talk: ItemAnswer['talk']) =>
    settle(async () => {
      const { id, branch } = answerWith().item
      queries.setQueryData(threadsKey('made-up', id, branch?.head_sha), {
        read_at,
        threads: talk,
      })
    })
  await show(answerWith())
  await code('2027-01-01T00:00:00Z', [thread()])
  await settle(async () => {
    setAnswer(KEY, 'old', 'Not needed')
    const before = beforeOf(now)
    addOpen(KEY, {
      id: 'lost',
      at: Date.now(),
      action: comment,
      extra: { body: 'Not needed' },
      about: 'old',
      before,
      from: {},
      since: before.read_at,
      failure: LOST,
      text: 'It may be there.',
    })
  })
  expect(shown()).toContain('It may be there.')
  await code('2027-01-02T00:00:00Z', [thread([mine()])])
  expect(shown()).toContain('The comment is posted.')
  expect(readDrafts(KEY).answers.old).toBeUndefined()
})

it('lets no older reading say what became of it', async () => {
  const off = act('stop_auto_merge')
  await show(answerWith({ can: [off] }))
  const before = beforeOf(now)
  await settle(async () =>
    addOpen(KEY, {
      id: 'lost',
      at: Date.now(),
      action: off,
      extra: {},
      before,
      from: {},
      since: before.read_at,
      failure: LOST,
      text: 'It may be off.',
    }),
  )
  // As another window has it, from before auto-merge was on.
  await show(answerWith(), '2026-12-01T00:00:00Z')
  expect(shown()).toContain('It may be off.')
  await show(answerWith())
  expect(shown()).toBe('Auto-merge is off. The answer got lost on the way.')
})

const words = () => document.querySelector<HTMLTextAreaElement>('form textarea')
async function type(text: string) {
  const box = words()
  if (!box) throw new Error('no box')
  const { set } =
    Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value') ??
    {}
  await settle(async () => {
    set?.call(box, text)
    box.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

it('puts what was written in a dialog into its box when it is not there', async () => {
  await show(answerWith())
  await settle(async () => setAnswer(KEY, COMMENT, 'Not needed'))
  await press('close with it')
  await type('Out of date')
  // Somebody else has closed it.
  calls.runAction.mockResolvedValueOnce({ unchanged: true })
  await submit()
  expect(document.querySelector('[role=dialog]')).toBeNull()
  expect(shown()).toContain('What you wrote was not sent')
  expect(readDrafts(KEY).answers[COMMENT]).toBe('Out of date')
})

it('keeps the words when the dialog is closed after a refusal', async () => {
  calls.runAction.mockRejectedValueOnce({ code: 'forbidden', message: 'No.' })
  await show(answerWith())
  await settle(async () => setAnswer(KEY, COMMENT, 'Not needed'))
  await press('close with it')
  await type('Out of date')
  await submit()
  await press('Close')
  expect(document.querySelector('[role=dialog]')).toBeNull()
  expect(readDrafts(KEY).answers[COMMENT]).toBe('Out of date')
})

it('tells an open question that it is done already, and loses no word', async () => {
  calls.runAction.mockRejectedValueOnce(LOST)
  await show(answerWith())
  await settle(async () => setAnswer(KEY, COMMENT, 'Not needed'))
  await press('close with it')
  await submit()
  await press('close with it')
  await type('Once more')
  await show(answerWith({ talk: [mine()] }, closed))
  const dialog = document.querySelector('[role=dialog]')
  expect(dialog?.textContent).toContain('It is closed.')
  await submit()
  expect(calls.runAction).toHaveBeenCalledTimes(1)
  await press('Close')
  expect(document.querySelector('[role=dialog]')).toBeNull()
  expect(readDrafts(KEY).answers[COMMENT]).toBe('Once more')
})

it('closes all the same after its comment went out alone', async () => {
  await show(answerWith())
  await settle(async () => setAnswer(KEY, COMMENT, 'Not needed'))
  now = answerWith({ talk: [mine()] })
  calls.runAction.mockRejectedValueOnce({ code: 'forbidden', message: 'No.' })
  await press('close with it')
  await submit()
  expect(document.querySelector('[role=dialog]')?.textContent).toContain(
    'The comment is posted',
  )
  now = answerWith({ talk: [mine()] }, closed)
  await submit()
  expect(calls.runAction.mock.calls.map(([, extra]) => extra)).toEqual([
    { comment: 'Not needed' },
    {},
  ])
  expect(document.querySelector('[role=dialog]')).toBeNull()
})

it('approves once more without the words that are there', async () => {
  await show(answerWith())
  await settle(async () => setAnswer(KEY, COMMENT, 'Not needed'))
  now = answerWith({ talk: [mine()] })
  calls.runAction.mockRejectedValueOnce({ code: 'half_done', message: 'No.' })
  await press('approve with it')
  await submit()
  expect(document.querySelector('[role=dialog]')?.textContent).toContain(
    'The comment is posted',
  )
  await submit()
  expect(calls.runAction.mock.calls.map(([, extra]) => extra)).toEqual([
    { body: 'Not needed' },
    {},
  ])
})

it('keeps a comment the answer says was not sent', async () => {
  calls.runAction.mockResolvedValue({
    unchanged: true,
    note: 'It was closed already.',
  })
  let outcome: unknown
  function Close() {
    const { run } = useItemActions()
    return (
      <button
        type="button"
        onClick={() =>
          void run(act('close'), { [NOTE]: 'Not needed' }).then((became) => {
            outcome = became
          })
        }
      >
        with a comment
      </button>
    )
  }
  await settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemActionsProvider
          worker="made-up"
          answer={answerWith()}
          latest={answerWith()}
          service="Harbor"
          me="mira"
          moved={null}
          readAgain={async () =>
            answerWith({}, { state: { category: 'closed' } })
          }
        >
          <Close />
        </ItemActionsProvider>
      </QueryClientProvider>,
    ),
  )
  await press('with a comment')
  expect(outcome).toMatchObject({
    note: 'missing',
    text: 'Nothing had to be changed. It was closed already. What you wrote was not sent.',
  })
})

it('reads earlier parts again once something was said', async () => {
  let talk: ReturnType<typeof useEarlierTalk>
  function Said({ answer }: { answer: ItemAnswer }) {
    talk = useEarlierTalk('made-up', answer)
    return null
  }
  const show = (more: Partial<ItemAnswer>) => {
    const answer = answerWith(more)
    return settle(async () =>
      root.render(
        <QueryClientProvider client={queries}>
          <ItemActionsProvider
            worker="made-up"
            answer={answer}
            latest={answer}
            service="Harbor"
            moved={null}
            readAgain={async () => answer}
          >
            <Said answer={answer} />
          </ItemActionsProvider>
        </QueryClientProvider>,
      ),
    )
  }
  const ids = () => talk.talk.map(({ id, resolved }) => `${id} ${resolved}`)
  const part = (resolved: boolean) => ({
    talk: [said('old', { resolved })],
    earlier: null,
  })
  calls.callWorker.mockResolvedValue(part(false))
  const newest = [said('new', { resolved: false })]
  await show({ talk: newest, earlier: 'p' })
  await settle(async () => talk.readEarlier())
  expect(ids()).toEqual(['old false', 'new false'])

  calls.callWorker.mockResolvedValue(part(true))
  const later = [...newest, said('answer', { resolved: false })]
  await show({ talk: later, earlier: 'p' })
  expect(ids()).toEqual(['old true', 'new false', 'answer false'])

  // All of it is there now: what was deleted meanwhile goes.
  await show({ talk: later })
  expect(ids()).toEqual(['new false', 'answer false'])
})

it('keeps what was begun by the lasting id, on its own site', () => {
  const { item } = answerWith({}, { ref: '10' })
  const key = keyOf('made-up', item)
  // Another name after a move or a rename, but the same item.
  expect(keyOf('made-up', { ...item, id: 'issue:code.example/b#2' })).toBe(key)
  expect(keyOf('made-up', { ...item, host: 'b.example' })).not.toBe(key)
  expect(keyOf('made-up', { ...item, ref: null })).toBe(KEY)
})
