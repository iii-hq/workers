// @vitest-environment jsdom
import { act } from 'react'
import { afterEach, expect, it, vi } from 'vitest'
import type { ItemAction, Talk } from '../../types'
import { REVIEW as SUMMARY } from '../drafts'
import { alone } from '../writes'
import {
  action,
  answerAt,
  button,
  COMMENT,
  calls,
  commentOn,
  file,
  part,
  place,
  press,
  REVIEW,
  reload,
  settle,
  show,
  write,
} from './files-tab.fixtures'
import { draftsKey, readDrafts, setAnswer } from './review-drafts'

const KEY = draftsKey('made-up', answerAt('aaa').item.id)
const STORE = 'iii::items-review-drafts'

/** What a screen reader says about a button beside its name. */
const reasonOf = (name: string | RegExp) =>
  document.getElementById(button(name).getAttribute('aria-describedby') ?? '')
    ?.textContent
const thread = (more: Partial<Talk> = {}): Talk => ({
  id: 't1',
  at: '2026-12-01T00:00:00Z',
  kind: 'thread',
  body: { markup: 'markdown', value: 'Is this right?' },
  on: { path: 'a.ts', new_line: 2, head_sha: 'aaa' },
  resolved: false,
  can: [action('comment'), action('resolve')],
  ...more,
})
/** The browser's locks, with what another window does before this one's turn. */
const lockAfter = (other: () => void, free = true) =>
  vi.stubGlobal('navigator', {
    userAgent: navigator.userAgent,
    platform: navigator.platform,
    locks: {
      request: async (
        _: string,
        __: object,
        work: (lock: unknown) => unknown,
      ) => {
        other()
        return work(free ? {} : null)
      },
    },
  })
/** Another window's change, before this one has heard of it. */
const elsewhere = (
  change: (drafts: ReturnType<typeof readDrafts>) => unknown,
) => {
  const all = JSON.parse(localStorage.getItem(STORE) ?? '{}')
  localStorage.setItem(
    STORE,
    JSON.stringify({ ...all, [KEY]: change(all[KEY]) }),
  )
}
const held = () => {
  let end = () => {}
  const wait = new Promise<void>((resolve) => {
    end = resolve
  })
  return { wait, end: () => act(async () => end()) }
}

afterEach(() => vi.unstubAllGlobals())

it('sends nothing while another write of the item is under way', async () => {
  calls.callWorker.mockResolvedValue(
    part([file('a.ts')], { threads: [thread()] }),
  )
  await show(answerAt('aaa'))
  await commentOn('a.ts', 3, 'Why?')
  await press('Finish review')
  const other = held()
  let ended: Promise<boolean> | undefined
  await act(async () => {
    ended = alone(KEY, action('close'), () => other.wait)
  })
  for (const name of ['Send 1 comment', 'Resolve']) {
    expect(button(name).hasAttribute('disabled')).toBe(true)
    expect(reasonOf(name)).toBe('Something is still being sent.')
  }
  await other.end()
  await ended
  expect(button('Send 1 comment').hasAttribute('disabled')).toBe(false)
})

it('says that nothing was sent when another window is sending', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa'))
  await commentOn('a.ts', 2, 'Why?')
  await press('Finish review')
  lockAfter(() => {}, false)
  await press('Send 1 comment')
  expect(calls.runAction).not.toHaveBeenCalled()
  expect(place.textContent).toContain(
    'Something else is still on its way, here or in another window. Nothing was sent.',
  )
  expect(place.textContent).toContain('1 comment not sent')
})

it('doesn’t send again what another window has sent meanwhile', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa', [COMMENT]))
  await commentOn('a.ts', 2, 'First')
  await commentOn('a.ts', 3, 'Second')
  await press('Finish review')
  lockAfter(() =>
    elsewhere((drafts) => ({
      ...drafts,
      comments: drafts.comments.filter(({ body }) => body !== 'First'),
    })),
  )
  await press('Send 2 comments')
  expect(calls.runAction).toHaveBeenCalledTimes(1)
  expect(calls.runAction.mock.calls[0][1]).toMatchObject({ text: 'Second' })
  expect(place.textContent).toContain('The comment is posted.')
  expect(readDrafts(KEY).comments).toHaveLength(0)
})

it('doesn’t post an answer again that another window has posted', async () => {
  calls.callWorker.mockResolvedValue(
    part([file('a.ts')], { threads: [thread()] }),
  )
  await show(answerAt('aaa'))
  await press('Answer')
  await write('It is')
  lockAfter(() => elsewhere((drafts) => ({ ...drafts, answers: {} })))
  await press('Answer')
  expect(calls.runAction).not.toHaveBeenCalled()
  expect(place.textContent).toContain('sent or changed in another window')
})

it('keeps what is written on while the review is on its way', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa'))
  await commentOn('a.ts', 2, 'Why?')
  await press('Finish review')
  await write('Good')
  const sending = held()
  calls.runAction.mockReturnValueOnce(sending.wait)
  await press('Send 1 comment')
  expect(calls.runAction.mock.calls[0][1]).toMatchObject({ body: 'Good' })
  await write('Good, but')
  await sending.end()
  await settle()
  expect(place.textContent).toContain('The review is sent.')
  expect(readDrafts(KEY).answers[SUMMARY]).toBe('Good, but')
})

it('clears the summary that was sent', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa'))
  await commentOn('a.ts', 2, 'Why?')
  await act(async () => setAnswer(KEY, SUMMARY, 'Good '))
  await press('Finish review')
  await press('Send 1 comment')
  expect(calls.runAction.mock.calls[0][1]).toMatchObject({ body: 'Good' })
  expect(readDrafts(KEY).answers[SUMMARY]).toBeUndefined()
})

it('leaves a line comment there on Escape once something is written', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa'))
  const box = () => place.querySelector('textarea')
  const pressEscape = () =>
    act(async () => {
      box()?.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }),
      )
    })
  await act(async () => calls.comment('a.ts', 2))
  await write('Half a sen')
  expect(document.activeElement).toBe(box())
  await pressEscape()
  expect(box()?.value).toBe('Half a sen')
  expect(document.activeElement).not.toBe(box())
  await write('')
  await pressEscape()
  expect(box()).toBeNull()
})

it('sends the new comments only, and the old one once it is placed again', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa'))
  await commentOn('a.ts', 2, 'Same line')
  await commentOn('a.ts', 3, 'Other line')
  await reload()
  calls.callWorker.mockResolvedValue(
    part([file('a.ts', { patch: '@@ -1,2 +1,3 @@\n one\n+two\n four' })], {
      head_sha: 'bbb',
    }),
  )
  await show(answerAt('bbb'))
  await press('Finish review')
  expect(place.textContent).toContain(
    '2 comments written on an earlier commit are left out.',
  )
  expect(() => button(/^Send/)).toThrow()

  // Only the one whose line still says the same can go there again.
  const again = [
    ...place.querySelectorAll('section[aria-label] button'),
  ].filter(({ textContent }) => textContent === 'Place it on the same line')
  expect(again).toHaveLength(1)
  await act(async () => (again[0] as HTMLElement).click())
  expect(place.textContent).toContain(
    '1 comment written on an earlier commit is left out.',
  )
  await press('Send 1 comment')
  expect(calls.runAction.mock.calls[0]).toEqual([
    REVIEW,
    {
      comments: [
        {
          on: { path: 'a.ts', head_sha: 'bbb', version: 'v1', new_line: 2 },
          body: 'Same line',
        },
      ],
    },
  ])
  expect(readDrafts(KEY).comments.map(({ body }) => body)).toEqual([
    'Other line',
  ])
})

it('leads the links in a conversation to the service', async () => {
  const body = { markup: 'markdown', value: '[The plan](../plan.md)' }
  calls.callWorker.mockResolvedValue(
    part([file('a.ts')], { threads: [thread({ body })] }),
  )
  await show(answerAt('aaa'))
  const link = [...place.querySelectorAll('a')].find(
    ({ textContent }) => textContent === 'The plan',
  )
  expect(link?.href).toBe('https://git.example.com/pier/plan.md')
})

it('marks an answer in the code that not everybody can read', async () => {
  const body = { markup: 'markdown' as const, value: 'Only for us' }
  const replies = [{ id: 'r1', at: '', body, hidden: 'internal' }]
  calls.callWorker.mockResolvedValue(
    part([file('a.ts')], { threads: [thread({ replies })] }),
  )
  await show(answerAt('aaa'))
  const answer = [...place.querySelectorAll('article')].at(-1)?.textContent
  expect(answer).toContain('Only for us')
  expect(answer).toContain('Internal')
})

it('says why something can’t be pressed, also to a screen reader', async () => {
  const blocked = (name: string, more: Partial<ItemAction> = {}) =>
    action(name, { blocked: { why: `No ${name} here` }, ...more })
  calls.callWorker.mockResolvedValue(
    part([file('a.ts', { can: [blocked('view_file')] })], {
      threads: [thread({ can: [blocked('comment'), blocked('resolve')] })],
    }),
  )
  await show(answerAt('aaa'))
  expect(reasonOf('Resolve')).toBe('No resolve here')
  expect(reasonOf('Answer')).toBe('No comment here')
  const tick = place.querySelector('[role=checkbox]')
  expect(
    document.getElementById(tick?.getAttribute('aria-describedby') ?? '')
      ?.textContent,
  ).toBe('No view_file here')
})

const LOST = Object.assign(new Error('No answer.'), { code: 'TIMEOUT' })
const arrived = (body: string, new_line: number): Talk =>
  thread({
    id: `new ${body}`,
    body: { markup: 'markdown', value: body },
    on: { path: 'a.ts', new_line, head_sha: 'aaa' },
  })

it('takes a comment that arrived without an answer off the list', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  const answer = answerAt('aaa')
  await show(answer)
  await commentOn('a.ts', 2, 'Why?')
  await press('Finish review')
  calls.runAction.mockRejectedValueOnce(LOST)
  await press('Send 1 comment')
  expect(place.textContent).toContain('may have been done')
  expect(readDrafts(KEY).comments).toHaveLength(1)

  // The same words on another line are somebody else's.
  const read = (minute: number) => ({
    ...answer,
    read_at: `2026-12-24T09:0${minute}:00Z`,
  })
  await show({ ...read(1), talk: [arrived('Why?', 3)] })
  expect(readDrafts(KEY).comments).toHaveLength(1)
  await show({ ...read(2), talk: [arrived('Why?', 2)] })
  expect(readDrafts(KEY).comments).toHaveLength(0)
  expect(place.textContent).not.toContain('not sent')
})

it('still warns after another item was open', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa'))
  await commentOn('a.ts', 2, 'Why?')
  await press('Finish review')
  calls.runAction.mockRejectedValueOnce(LOST)
  await press('Send 1 comment')
  await reload()
  await show(answerAt('aaa'))
  expect(place.textContent).toContain('may have been done')
})

it('sends nothing twice from behind a question', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa', [{ ...REVIEW, asks: true }]))
  await commentOn('a.ts', 2, 'First')
  await commentOn('a.ts', 3, 'Second')
  await press('Finish review')
  await press('Send 2 comments')
  const confirm = () =>
    act(async () =>
      document
        .querySelector<HTMLElement>('[role=dialog] [type=submit]')
        ?.click(),
    )
  expect(calls.runAction).not.toHaveBeenCalled()
  // Meanwhile another window sends the first one.
  elsewhere((drafts) => ({ ...drafts, comments: drafts.comments.slice(1) }))
  await confirm()
  await settle()
  expect(
    calls.runAction.mock.calls.map(([, { comments }]) =>
      comments.map(({ body }: { body: string }) => body),
    ),
  ).toEqual([['Second']])
})

it('sends what was changed in the question, and no summary twice', async () => {
  calls.callWorker.mockResolvedValue(part([file('a.ts')]))
  await show(answerAt('aaa', [{ ...REVIEW, asks: true }]))
  await commentOn('a.ts', 2, 'Why?')
  await act(async () => setAnswer(KEY, SUMMARY, 'Old'))
  await press('Finish review')
  await press('Send 1 comment')
  const box = document.querySelector<HTMLTextAreaElement>(
    '[role=dialog] textarea',
  )
  const type = (text: string) =>
    act(async () => {
      Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        'value',
      )?.set?.call(box, text)
      box?.dispatchEvent(new Event('input', { bubbles: true }))
    })
  const confirm = () =>
    act(async () =>
      document
        .querySelector<HTMLElement>('[role=dialog] [type=submit]')
        ?.click(),
    )
  await type('New')
  await confirm()
  await settle()
  expect(calls.runAction.mock.calls[0][1]).toMatchObject({
    body: 'New',
    comments: [{ body: 'Why?' }],
  })

  // This time another window sends the summary while the question stands.
  calls.runAction.mockClear()
  await commentOn('a.ts', 3, 'And this?')
  await act(async () => setAnswer(KEY, SUMMARY, 'Again'))
  await press('Finish review')
  await press('Send 1 comment')
  elsewhere((drafts) => ({ ...drafts, answers: {} }))
  await confirm()
  await settle()
  expect(calls.runAction).not.toHaveBeenCalled()
})
