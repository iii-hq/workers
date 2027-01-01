// @vitest-environment jsdom
import { act, type ReactNode, useContext } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { setMentionSessionOpener } from '@/lib/mentions/open-session'
import { iiiMentionRuntime, setMentionRuntime } from '@/lib/mentions/runtime'
import { entrySegments } from '@/lib/sessions/entry-mapper'
import { getChatMessageFocus } from '@/lib/trace-links'
import type { Conversation, Message } from '@/types/chat'
import { ForkReplyButton } from './ForkReplyButton'
import { ForkLinesUnder } from './ForkRows'
import { copiesOf, ForkContext, type ForkLinks, originalOf } from './fork-links'
import { forgetForksForTests } from './fork-runs'
import { useForkChat } from './use-fork-chat'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: async () => ({ call }),
}))

let container: HTMLDivElement
let root: Root
const opened = vi.fn()
const failed = vi.fn()
let forgetOpener: () => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  forgetForksForTests()
  sessionStorage.clear()
  setMentionRuntime({
    listProviders: async () => [
      {
        v: 1,
        name: 'session',
        label: 'Sessions',
        icon: 'session',
        search: 'session::mention::search',
        getFunctionId: 'session::mention::get',
      },
    ],
    search: async () => [],
    get: async (_provider, id) =>
      id === 'gone'
        ? null
        : {
            id,
            label: `Title of ${id}`,
            open: { session: id },
            // The session's record, as session-manager answers it.
            data: { metadata: { fs_scope: { root: '/w' } } },
          },
  })
  forgetOpener = setMentionSessionOpener(opened)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  forgetOpener()
  setMentionRuntime(iiiMentionRuntime)
  for (const mock of [call, opened, failed]) mock.mockReset()
  vi.unstubAllGlobals()
})

async function settle() {
  for (let i = 0; i < 4; i++) {
    await act(async () => {
      await new Promise<void>((resolve) => setTimeout(resolve, 0))
    })
  }
}
async function render(node: ReactNode) {
  await act(async () => root.render(node))
  await settle()
}

const said = (id: string, role: 'user' | 'assistant', createdAt: number) =>
  ({ id, role, content: id, createdAt }) as Message
const reply = (
  id: string,
  timestamp: number,
  origin: Record<string, unknown>,
) =>
  entrySegments({
    entry_id: id,
    origin,
    message: {
      role: 'assistant',
      content: [{ type: 'text', text: id }],
      stop_reason: 'end',
      model: 'm',
      provider: 'p',
      timestamp,
    },
  })
const chat = (over: Partial<Conversation> = {}) =>
  ({
    id: 'main',
    title: 'Webhook retries',
    createdAt: 0,
    messages: [
      said('e1', 'user', 1),
      said('e2:0', 'assistant', 2),
      said('e3', 'user', 3),
      said('e4', 'assistant', 4),
    ],
    ...over,
  }) as Conversation
const copy = (id: string, at: number, entry?: string) =>
  chat({
    id,
    createdAt: at,
    forkedFrom: 'main',
    ...(entry
      ? { forkPoint: { source_entry_id: entry, entry_id: `${id}-${entry}` } }
      : {}),
  })

function Chat({
  conversation = chat(),
  known,
  canFork = true,
  working = false,
  words,
  peek,
}: {
  conversation?: Conversation
  known?: Conversation[]
  canFork?: boolean
  working?: boolean
  words?: string
  peek?: ReactNode
}) {
  const { links, forkFromHere } = useForkChat({
    conversation,
    known,
    canFork,
    working,
    onStarted: () => {},
    onFailed: failed,
  })
  return (
    <ForkContext.Provider value={links}>
      {peek}
      {conversation.messages.map((m) => (
        <div key={m.id} data-row={m.id}>
          <ForkLinesUnder messageId={m.id} />
        </div>
      ))}
      {conversation.messages
        .filter((m) => m.role === 'assistant')
        .map((m) => (
          <div key={m.id} data-footer={m.id}>
            <ForkReplyButton reply={m} />
          </div>
        ))}
      <button
        type="button"
        data-command=""
        onClick={() => void forkFromHere(words ?? '')}
      />
    </ForkContext.Provider>
  )
}
const FORK = '[data-footer="e2:0"] [data-message-action="fork"]'
const button = () => container.querySelector<HTMLButtonElement>(FORK)
const forkable = () =>
  [...container.querySelectorAll('[data-message-action="fork"]')].map((b) =>
    b.closest('[data-footer]')?.getAttribute('data-footer'),
  )
const row = (id: string) =>
  container.querySelector(`[data-row="${id}"]`)?.textContent
async function click(selector: string) {
  const target = container.querySelector<HTMLElement>(selector)
  await act(async () => target?.click())
  await settle()
}

describe('the Fork button', () => {
  it('forks at its reply, opens the copy and sends nothing', async () => {
    call.mockResolvedValue({ session_id: 'copy' })
    await render(<Chat />)
    await click(FORK)
    expect(call.mock.calls).toEqual([
      [
        'harness::fork',
        {
          session_id: 'main',
          entry_id: 'e2',
          idempotency_key: expect.any(String),
        },
        { timeoutMs: 90_000 },
      ],
    ])
    expect(opened).toHaveBeenCalledWith('copy')
  })

  it('makes one copy of two clicks', async () => {
    let answer = (_: unknown) => {}
    call.mockReturnValue(new Promise((resolve) => (answer = resolve)))
    await render(<Chat />)
    await click(FORK)
    expect(button()?.ariaDisabled).toBe('true')
    expect(row('e2:0')).toBe('Forking…')
    await click(FORK)
    expect(call).toHaveBeenCalledTimes(1)
    await act(async () => answer({ session_id: 'copy' }))
    await settle()
    expect(button()?.ariaDisabled).toBe('false')
    expect(row('e2:0')).toBe('')
  })

  // A phone's menu unmounts with the tap, and the next one is a new item.
  it('is one fork for a reply, whoever asks for it', async () => {
    let links: ForkLinks | null = null
    const Peek = () => {
      links = useContext(ForkContext)
      return null
    }
    call.mockReturnValue(new Promise(() => {}))
    await render(<Chat peek={<Peek />} />)
    await act(async () => {
      void links?.fork?.('e2')
      void links?.fork?.('e2')
      void links?.fork?.('e4')
    })
    expect(call).toHaveBeenCalledTimes(2)
  })

  it('waits for the running turn', async () => {
    await render(<Chat working />)
    // `e3` asked what `e4` answers; `e2` is from the turn before.
    expect(button()).not.toBeNull()
    expect(
      container.querySelector('[data-footer="e4"] [data-message-action]'),
    ).toBeNull()
  })

  it('asks again with the same key when the answer got lost', async () => {
    call
      .mockRejectedValueOnce(new Error('connection closed'))
      .mockResolvedValueOnce({ session_id: 'copy' })
    await render(<Chat />)
    await click(FORK)
    expect(call).toHaveBeenCalledTimes(2)
    expect(call.mock.calls[1]).toEqual(call.mock.calls[0])
    expect(opened).toHaveBeenCalledWith('copy')
    expect(failed).not.toHaveBeenCalled()
  })

  it("says why in the harness's words, and asks once", async () => {
    const message = 'Codex can’t be forked yet.'
    call.mockRejectedValue(
      new Error(JSON.stringify({ code: 'unsupported_by_harness', message })),
    )
    await render(<Chat />)
    await click(FORK)
    expect(call).toHaveBeenCalledTimes(1)
    expect(failed).toHaveBeenCalledWith(message)
    expect(opened).not.toHaveBeenCalled()
  })

  // Prevents: two notices for one refusal.
  it('says once why, however often it was asked for', async () => {
    let refuse = (_: Error) => {}
    call.mockReturnValue(new Promise((_, reject) => (refuse = reject)))
    await render(<Chat words="it" />)
    await click(FORK)
    await click(FORK)
    const message = 'A question waits.'
    const no = new Error(JSON.stringify({ code: 'question_waits', message }))
    await act(async () => refuse(no))
    await settle()
    expect(failed.mock.calls).toEqual([[message]])
  })

  it('leaves the person where they went meanwhile', async () => {
    let answer = (_: unknown) => {}
    call.mockReturnValue(new Promise((resolve) => (answer = resolve)))
    await render(<Chat />)
    await click(FORK)
    await render(<Chat conversation={chat({ id: 'other' })} />)
    await act(async () => answer({ session_id: 'copy' }))
    await settle()
    expect(opened).not.toHaveBeenCalled()
  })

  // Prevents: a button that comes back because a message joined the turn.
  it('stays away from a turn that took a message in', async () => {
    const messages = [
      said('e1', 'user', 1),
      said('e2:0', 'assistant', 2),
      said('e3', 'user', 3),
      said('e_t_9f_0_assistant', 'assistant', 4),
      said('e5', 'user', 5),
      said('e_t_9f_1_assistant', 'assistant', 6),
    ]
    // Also while the turn has written nothing since the message.
    for (const length of [4, 5, 6]) {
      const soFar = chat({ messages: messages.slice(0, length) })
      await render(<Chat working conversation={soFar} />)
      expect(forkable(), `${length} rows`).toEqual(['e2:0'])
    }
    // "Forking…" stands where the harness cuts, not under half a reply.
    call.mockReturnValue(new Promise(() => {}))
    await click('[data-command]')
    expect(row('e2:0')).toBe('Forking…')
    expect(row('e_t_9f_1_assistant')).toBe('')
  })

  it('uses the named turn on both sides of a message that joined it', async () => {
    const messages = [
      ...reply('e_t_live_0_assistant', 1, { turn_id: 't_done' }),
      ...reply('cc_1', 2, { turn_id: 't_live' }),
      said('joined', 'user', 3),
      ...reply('e_t_other_1_assistant', 4, { turn_id: 't_live' }),
    ]
    await render(<Chat working conversation={chat({ messages })} />)
    expect(forkable()).toEqual(['e_t_live_0_assistant:0'])
    call.mockReturnValue(new Promise(() => {}))
    await click('[data-command]')
    expect(row('e_t_live_0_assistant:0')).toBe('Forking…')
  })

  it('matches unnamed entries by id to a turn with opaque entry ids', async () => {
    const messages = [
      ...reply('e_t_live_0_assistant', 1, { turn_id: '' }),
      ...reply('e_t_live_1_assistant', 2, { turn_id: 7 }),
      said('joined', 'user', 3),
      ...reply('cc_2', 4, { turn_id: 't_live' }),
    ]
    await render(<Chat working conversation={chat({ messages })} />)
    expect(forkable()).toEqual([])
  })

  it('skips a private card for the button, the command and the copy link', async () => {
    const messages = [
      said('e2:0', 'assistant', 2),
      ...reply('card', 3, { person_only: true }),
    ]
    const conversation = chat({ messages })
    await render(<Chat conversation={conversation} />)
    expect(forkable()).toEqual(['e2:0'])
    call.mockReturnValue(new Promise(() => {}))
    await click('[data-command]')
    expect(row('e2:0')).toBe('Forking…')
    expect(copiesOf(conversation, [copy('a', 4)])).toEqual([['e2:0', ['a']]])
  })

  it('is not there where a copy could not go on', async () => {
    await render(<Chat canFork={false} />)
    expect(button()).toBeNull()
  })
})

describe('/fork', () => {
  it('forks at the last reply and leaves the words unsent in the copy', async () => {
    call.mockImplementation(async (id: string) =>
      id === 'harness::fork' ? { session_id: 'copy' } : {},
    )
    await render(<Chat words="with Postgres" />)
    await click('[data-command]')
    expect(call.mock.calls).toEqual([
      [
        'harness::fork',
        {
          session_id: 'main',
          draft: 'with Postgres',
          idempotency_key: expect.any(String),
        },
        { timeoutMs: 90_000 },
      ],
    ])
    expect(opened).toHaveBeenCalledWith('copy')
  })
})

describe('a chat with no finished reply in sight', () => {
  it('says nowhere that it is being forked', async () => {
    call.mockReturnValue(new Promise(() => {}))
    const messages = [said('e_t_9f_0_assistant', 'assistant', 4)]
    await render(<Chat working conversation={chat({ messages })} />)
    await click('[data-command]')
    expect(call).toHaveBeenCalledTimes(1)
    expect(row('e_t_9f_0_assistant')).toBe('')
  })
})

describe('the links', () => {
  it('shows a copy under the reply it was made at, and more than three as a number', async () => {
    const side = chat({
      id: 'side',
      createdAt: 9,
      forkedFrom: 'main',
      sessionMetadata: { side_chat_of: 'main' },
    })
    const known = [copy('b', 8, 'e4'), copy('a', 5, 'e2'), side]
    await render(<Chat known={known} />)
    expect(row('e2:0')).toContain('Open forkTitle of a')
    expect(row('e4')).toContain('Open forkTitle of b')
    expect(row('e1')).toBe('')
    expect(container.textContent).not.toContain('Title of side')

    const four = ['a', 'b', 'c', 'd'].map((id, at) => copy(id, 10 + at, 'e2'))
    await render(<Chat known={four} />)
    expect(row('e2:0')).toBe('4 forks from here')
    await click('[data-row="e2:0"] button')
    expect(row('e2:0')).toContain('Title of d')
    await click('[data-row="e2:0"] button')
    expect(row('e2:0')).toBe('4 forks from here')
  })

  it('says in the copy where it came from, under the last copied row', async () => {
    const messages = [
      said('c1', 'user', 1),
      said('c2', 'assistant', 2),
      said('n1', 'user', 12),
    ]
    const own = {
      ...copy('c', 10),
      messages,
      workingDir: '/w',
      forkPoint: { source_entry_id: 'e2', entry_id: 'c2' },
    }
    // The original needn't be in the sidebar's list for any of it.
    await render(<Chat conversation={own} />)
    expect(row('c2')).toBe(
      'Forked fromTitle of main· Both work in the same folder',
    )
    // It opens at the reply that was forked.
    await click('[data-row="c2"] button')
    expect(opened).toHaveBeenCalledWith('main')
    expect(getChatMessageFocus()).toMatchObject({
      sessionId: 'main',
      entryId: 'e2',
    })
    await render(<Chat conversation={{ ...own, workingDir: '/other' }} />)
    expect(row('c2')).toBe('Forked fromTitle of main')
    await render(<Chat conversation={{ ...own, forkedFrom: 'gone' }} />)
    expect(row('c2')).toBe('Forked from a deleted chat')
  })

  // Prevents: "Open fork" under a reply nobody forked.
  it('stands under the reply above a call, and nowhere while it is not loaded', () => {
    const messages = [
      said('e1', 'user', 1),
      said('e2:0', 'assistant', 2),
      {
        ...said('e2:1', 'assistant', 2),
        role: 'function-call',
        resultEntryId: 'r2',
      } as unknown as Message,
      said('e3', 'user', 3),
      said('e4', 'assistant', 4),
    ]
    const at = (entry: string) =>
      copiesOf(chat({ messages }), [copy('a', 9, entry)])
    expect(at('r2')).toEqual([['e2:0', ['a']]])
    expect(at('e2')).toEqual([['e2:0', ['a']]])
    expect(at('further-up')).toEqual([])
  })

  it('finds the row of an old copy, which names no entry, by its time', () => {
    const own = { ...copy('c', 3), messages: chat().messages }
    expect(originalOf(own)).toEqual({
      id: 'main',
      under: 'e2:0',
      folder: null,
    })
    expect(copiesOf(chat(), [copy('a', 4)])).toEqual([['e3', ['a']]])
    expect(originalOf({ ...own, messages: [] })?.under).toBeNull()
    expect(originalOf(chat())).toBeNull()
  })
})
