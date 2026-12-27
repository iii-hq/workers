// @vitest-environment jsdom
import { act } from 'react'
import { flushSync } from 'react-dom'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { TranscriptItem } from '@/lib/sessions/types'
import type { Message } from '@/types/chat'
import { type FindHistory, useChatFind } from './use-chat-find'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const findInSession = vi.hoisted(() => vi.fn())
vi.mock('@/lib/sessions/api', () => ({ findInSession }))

const said = (id: string, content: string): Message => ({
  id,
  role: 'user',
  content,
  createdAt: 0,
})
const above = (entry_id: string, text: string) =>
  ({
    entry_id,
    message: { role: 'user', content: [{ type: 'text', text }], timestamp: 0 },
  }) as TranscriptItem
const wordsOf = (message: Message) =>
  message.role === 'user' || message.role === 'assistant'
    ? message.content
    : null

const hit = (entryId: string, words: string, word = words) => ({
  entryId,
  words,
  word,
})

let find: ReturnType<typeof useChatFind>
/** Every hit the list was sent to, also in a draw that was soon replaced. */
let gone: string[] = []
let inView: string[] = []
let draws = 0
const loadBackTo = vi.fn<(entryId: string) => Promise<void>>()
type Props = {
  messages: Message[]
  history: FindHistory
}
function Probe({ messages, history }: Props) {
  draws++
  find = useChatFind({
    sessionId: 's',
    messages,
    wordsOf,
    history,
    loadBackTo,
    inView: () => inView,
  })
  if (find.marks?.active && find.marks.visit) {
    gone.push(`${find.marks.needle} ${find.marks.active.messageId}`)
  }
  return null
}

let root: ReturnType<typeof createRoot>
const show = (props: Props) =>
  act(async () => root.render(<Probe {...props} />))
const type = (text: string) =>
  act(async () => {
    find.setQuery(text)
  })
const pause = () => act(async () => vi.advanceTimersByTimeAsync(300))

const here = [
  said('m1', 'a box'),
  said('m2', 'nothing'),
  said('m3', 'a **bo**x and a box'),
]
const whole = { hasMore: false }
const part = { hasMore: true, oldestEntryId: 'm1' }

beforeEach(() => {
  vi.useFakeTimers()
  findInSession.mockReset()
  loadBackTo.mockReset()
  loadBackTo.mockResolvedValue()
  inView = []
  gone = []
  root = createRoot(document.createElement('div'))
})
afterEach(() => {
  act(() => root.unmount())
  vi.useRealTimers()
})

describe('useChatFind', () => {
  it('does not go to the hit of the search before when opened again at once', async () => {
    await show({ messages: here, history: whole })
    await act(async () => find.show())
    await type('box')
    gone = []
    await act(async () => {
      flushSync(() => find.close())
      inView = ['m3']
      flushSync(() => find.show())
      // What was typed before the copy behind has caught up.
      flushSync(() => find.setQuery('nothing'))
    })
    expect(gone.filter((one) => one.startsWith('box'))).toEqual([])
    expect(find.marks?.active).toEqual({ messageId: 'm2', occurrence: 0 })
  })

  it('draws nothing by itself while it is closed, and knows all when opened', async () => {
    await show({ messages: here.slice(0, 1), history: whole })
    draws = 0
    await show({ messages: here.slice(0, 2), history: whole })
    await show({ messages: here, history: whole })
    expect(draws).toBe(2)
    await act(async () => find.show())
    await type('box')
    expect(find.total).toBe(3)
    // Closed and opened again: the text is still there, and counted anew.
    await act(async () => find.close())
    await show({ messages: [...here, said('m4', 'box')], history: whole })
    await act(async () => find.show())
    expect(find.total).toBe(4)
  })

  it('counts what is loaded, begins at the message in view and goes round', async () => {
    await show({ messages: here, history: whole })
    inView = ['a-call', 'm2', 'm3']
    await act(async () => find.show())
    await type('box')
    expect([find.index, find.total]).toEqual([1, 3])
    expect(find.marks?.active).toEqual({ messageId: 'm3', occurrence: 0 })
    await act(async () => find.step(1))
    expect(find.marks?.active).toEqual({ messageId: 'm3', occurrence: 1 })
    await act(async () => find.step(1))
    expect(find.index).toBe(0)
    await act(async () => find.step(-1))
    expect(find.index).toBe(2)
    await pause()
    expect(findInSession).not.toHaveBeenCalled()
  })

  it('asks for what is above in pages, once for a word being typed', async () => {
    findInSession
      .mockResolvedValueOnce({
        messages: [above('e2', 'box box')],
        has_more: true,
        oldest_entry_id: 'e2',
      })
      .mockResolvedValueOnce({
        // The words stand apart: a candidate, no hit.
        messages: [
          above('e0', 'the box'),
          above('e1', '[b](https://a.example/box)'),
        ],
        has_more: false,
      })
    await show({ messages: here, history: part })
    inView = ['m3']
    await act(async () => find.show())
    await type('b')
    await type('bo')
    expect(find.counting).toBe(true)
    await pause()
    expect(findInSession.mock.calls).toEqual([
      ['s', 'bo', 'm1'],
      ['s', 'bo', 'e2'],
    ])
    expect(find.counting).toBe(false)
    expect([find.index, find.total]).toEqual([4, 6])
    await type('box')
    await pause()
    expect(findInSession).toHaveBeenCalledTimes(2)
    expect(find.total).toBe(6)
  })

  it('loads down to a hit above, and stays on it when it is there', async () => {
    findInSession.mockResolvedValue({
      messages: [above('e0', 'the box')],
      has_more: false,
    })
    await show({ messages: here, history: part })
    await act(async () => find.show())
    inView = ['m1']
    await type('box')
    await pause()
    expect(find.index).toBe(1)
    await act(async () => find.step(-1))
    expect(find.marks?.active).toBeNull()
    expect(loadBackTo.mock.calls).toEqual([['e0']])
    await show({
      messages: here,
      history: { ...part, loadingOlder: true },
    })
    await show({ messages: [said('e0', 'the box'), ...here], history: whole })
    expect(find.marks?.active).toEqual({ messageId: 'e0', occurrence: 0 })
    expect([find.index, find.total]).toEqual([0, 4])
    expect(loadBackTo).toHaveBeenCalledTimes(1)
  })

  it('begins at the message asked for, whatever is in view', async () => {
    await show({ messages: here, history: whole })
    inView = ['m1']
    await act(async () => find.showAt(hit('m3', 'box')))
    expect([find.open, find.query]).toEqual([true, 'box'])
    expect(find.marks?.active).toEqual({ messageId: 'm3', occurrence: 0 })
    expect(find.index).toBe(1)
    // From there it goes on as any search, and typing starts a new one.
    await act(async () => find.step(1))
    expect(find.marks?.active).toEqual({ messageId: 'm3', occurrence: 1 })
    await type('bo')
    expect(find.marks?.active).toEqual({ messageId: 'm1', occurrence: 0 })
  })

  it('waits for a message that is not loaded, and goes to no other first', async () => {
    findInSession.mockResolvedValue({
      messages: [above('e0', 'the box')],
      has_more: false,
    })
    // Asked for while the chat opens.
    await show({ messages: [], history: { hasMore: false, opening: true } })
    await act(async () => find.showAt(hit('e0', 'box')))
    await show({ messages: here, history: part })
    expect(find.index).toBe(-1)
    // Its id is enough: nobody has to find it first.
    expect(loadBackTo.mock.calls).toEqual([['e0']])
    await pause()
    expect(loadBackTo).toHaveBeenCalledTimes(1)
    await show({ messages: [said('e0', 'the box'), ...here], history: whole })
    expect(find.marks?.active).toEqual({ messageId: 'e0', occurrence: 0 })
    expect([...new Set(gone)]).toEqual(['box e0'])
  })

  it('gets there with a session-manager that cannot search', async () => {
    findInSession.mockResolvedValue(null)
    let came = () => {}
    loadBackTo.mockReturnValue(
      new Promise((done) => {
        came = done
      }),
    )
    await show({ messages: here, history: part })
    // Nothing of what is loaded has the word.
    await act(async () => find.showAt(hit('e0', 'lantern')))
    await pause()
    expect([find.index, find.marks?.active]).toEqual([-1, null])
    await show({ messages: [said('e0', 'a lantern'), ...here], history: whole })
    await act(async () => came())
    expect(find.marks?.active).toEqual({ messageId: 'e0', occurrence: 0 })
    expect([...new Set(gone)]).toEqual(['lantern e0'])
  })

  it('loads nothing for a message the chat opens with', async () => {
    await show({ messages: [], history: { hasMore: false, opening: true } })
    await act(async () => find.showAt(hit('m3', 'box')))
    await show({ messages: here, history: part })
    expect(find.marks?.active).toEqual({ messageId: 'm3', occurrence: 0 })
    expect(loadBackTo).not.toHaveBeenCalled()
  })

  it('does not wait for a message that is gone', async () => {
    findInSession.mockResolvedValue({ messages: [], has_more: false })
    await show({ messages: here, history: part })
    await act(async () => find.showAt(hit('taken-back', 'box')))
    await pause()
    expect([find.index, find.counting]).toEqual([2, false])
  })

  it('looks for one word when the words stand in two lines', async () => {
    const two = said('m4', '## Retry\n\nPolicy of the hook')
    await show({ messages: [...here, two], history: whole })
    await act(async () => find.showAt(hit('m4', 'Retry Policy', 'Policy')))
    expect([find.query, find.total]).toEqual(['Policy', 1])
    expect(find.marks?.active).toEqual({ messageId: 'm4', occurrence: 0 })
  })

  it('shows the nearest hits when that message does not show the words', async () => {
    await show({ messages: here, history: whole })
    inView = ['m3']
    await act(async () => find.showAt(hit('m2', 'box')))
    expect(find.marks?.active).toEqual({ messageId: 'm3', occurrence: 0 })
  })

  it('says when older messages could not be searched', async () => {
    findInSession.mockRejectedValueOnce(new Error('gone'))
    await show({ messages: here, history: part })
    await act(async () => find.show())
    await type('box')
    await pause()
    expect(find.failed).toBe('search')
    findInSession.mockResolvedValueOnce(null)
    await act(async () => find.retry())
    await pause()
    expect([find.failed, find.loadedOnly]).toEqual([null, true])
    expect(find.total).toBe(3)
  })

  const replied = (id: string, content: string): Message => ({
    id,
    role: 'assistant',
    content,
    createdAt: 0,
  })

  it('goes through both halves of a reply with a call in its middle', async () => {
    const halves = [replied('e:0', 'a box'), replied('e:2', 'box and box')]
    await show({ messages: halves, history: whole })
    inView = ['e']
    await act(async () => find.show())
    await type('box')
    const seen = [find.marks?.active]
    for (let i = 0; i < 3; i += 1) {
      await act(async () => find.step(1))
      seen.push(find.marks?.active)
    }
    expect(seen).toEqual([
      { messageId: 'e:0', occurrence: 0 },
      { messageId: 'e:2', occurrence: 0 },
      { messageId: 'e:2', occurrence: 1 },
      { messageId: 'e:0', occurrence: 0 },
    ])
  })

  it('goes to the hit of each letter, and never of one before it', async () => {
    await show({ messages: here, history: whole })
    await act(async () => find.show())
    const visits = new Set<string>()
    for (const text of ['b', 'bo', 'box']) {
      await type(text)
      expect(find.marks?.needle).toBe(text)
      visits.add(find.marks?.visit ?? '')
    }
    expect(visits.size).toBe(3)
  })

  it('opens again from where the person is now', async () => {
    await show({ messages: here, history: whole })
    inView = ['m3']
    await act(async () => find.show())
    await type('box')
    expect(gone.at(-1)).toBe('box m3')
    await act(async () => find.close())
    gone = []
    inView = ['m1']
    await act(async () => find.show())
    expect(new Set(gone)).toEqual(new Set(['box m1']))
  })

  it('stays at its hit when an answer brings another', async () => {
    await show({ messages: here, history: whole })
    inView = ['m2']
    await act(async () => find.show())
    await type('nothing')
    expect(find.marks?.active?.messageId).toBe('m2')
    inView = ['m3']
    await type('a box')
    const { active, visit } = find.marks ?? {}
    await show({
      messages: [...here, said('m4', 'a box, a box')],
      history: whole,
    })
    expect(find.marks).toMatchObject({ active, visit })
    await type('nothing')
    expect(find.marks?.active?.messageId).toBe('m2')
    await show({ messages: [...here, said('m4', 'nothing')], history: whole })
    expect(find.marks?.active?.messageId).toBe('m2')
    expect(find.total).toBe(2)
  })

  it('only counts a hit that comes after the search was over', async () => {
    await show({ messages: here, history: whole })
    await act(async () => find.show())
    await type('lamp')
    expect(find.total).toBe(0)
    await show({ messages: [...here, said('m4', 'a lamp')], history: whole })
    expect(find.total).toBe(1)
    expect(find.marks?.visit).toBeNull()
    await act(async () => find.step(1))
    expect(find.marks?.visit).not.toBeNull()
  })

  it('says when a hit above could not be loaded, and tries again', async () => {
    let arrive = () => {}
    loadBackTo.mockImplementation(
      () =>
        new Promise((resolve) => {
          arrive = resolve
        }),
    )
    findInSession.mockResolvedValue({
      messages: [above('e0', 'the lamp')],
      has_more: false,
    })
    await show({ messages: here, history: part })
    await act(async () => find.show())
    await type('lamp')
    await pause()
    expect(loadBackTo).toHaveBeenCalledTimes(1)
    expect(find.failed).toBeNull()
    await act(async () => arrive())
    expect(find.failed).toBe('load')
    await act(async () => find.retry())
    expect(loadBackTo).toHaveBeenCalledTimes(2)
    expect(find.failed).toBeNull()
  })

  it('goes to a hit that only the second try found', async () => {
    findInSession.mockRejectedValueOnce(new Error('gone'))
    await show({ messages: here, history: part })
    await act(async () => find.show())
    await type('lamp')
    await pause()
    expect([find.failed, find.total]).toEqual(['search', 0])
    findInSession.mockResolvedValueOnce({
      messages: [above('e0', 'the lamp')],
      has_more: false,
    })
    await act(async () => find.retry())
    await pause()
    expect(find.total).toBe(1)
    await show({ messages: [said('e0', 'the lamp'), ...here], history: whole })
    expect(find.marks?.active?.messageId).toBe('e0')
    expect(find.marks?.visit).not.toBeNull()
  })

  it('waits for a chat that is still opening', async () => {
    await show({ messages: [], history: { hasMore: false, opening: true } })
    await act(async () => find.show())
    await type('box')
    expect(find.counting).toBe(true)
    await show({ messages: here, history: whole })
    expect([find.counting, find.total]).toEqual([false, 3])
    expect(find.marks?.visit).not.toBeNull()
  })

  it('stays where it is when its hit is gone', async () => {
    const link = (end: string) => [
      ...here,
      { ...said('m4', `see [the box](https://a.example/box${end}`) },
    ]
    await show({ messages: link(''), history: whole })
    inView = ['m1']
    await act(async () => find.show())
    await type('box')
    await act(async () => find.step(-1))
    expect(find.marks?.active).toEqual({ messageId: 'm4', occurrence: 1 })
    const visit = find.marks?.visit
    await show({ messages: link(')'), history: whole })
    expect(find.marks?.active).toEqual({ messageId: 'm4', occurrence: 0 })
    expect(find.marks?.visit).toBe(visit)
    await show({ messages: here, history: whole })
    expect(find.marks?.active?.messageId).toBe('m3')
    expect(find.marks?.visit).toBe(visit)
  })

  it('asks again when the chat was read anew without its older part', async () => {
    findInSession.mockResolvedValue({ messages: [], has_more: false })
    await show({ messages: here, history: part })
    await act(async () => find.show())
    await type('box')
    await pause()
    // Older messages came: what is above them is known already.
    await show({
      messages: [said('e9', 'a box'), ...here],
      history: { hasMore: true, oldestEntryId: 'e9' },
    })
    await pause()
    expect(findInSession.mock.calls).toEqual([['s', 'box', 'm1']])
    // The newest page only, further down.
    await show({
      messages: [said('n1', 'a box')],
      history: { hasMore: true, oldestEntryId: 'n1' },
    })
    expect(find.counting).toBe(true)
    await pause()
    expect(findInSession.mock.calls.at(-1)).toEqual(['s', 'box', 'n1'])
    expect(find.counting).toBe(false)
  })
})
