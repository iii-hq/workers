import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { Message } from '../src/api'

/** As much of the browser as the model touches. */
function storage() {
  const store: Record<string, unknown> = {}
  Object.defineProperties(store, {
    getItem: { value: (k: string) => store[k] ?? null },
    setItem: {
      value: (k: string, v: string) => {
        store[k] = v
      },
    },
    removeItem: {
      value: (k: string) => {
        delete store[k]
      },
    },
  })
  return store
}
const status = {
  stage: 'ready',
  online: true,
  me: { name: 'ana', display_name: 'Ana' },
  team: { id: 't1', name: 'Team' },
  machine: 'mac',
  max_file_bytes: 1_000,
  code_not_kept: false,
  can: { things: false, voice: false, agents: false },
}
const message = (id: string, more: Partial<Message> = {}): Message => ({
  id,
  seq: 1,
  conversation: 'c',
  person: status.me,
  mine: true,
  at: 1,
  text: id,
  said: id,
  ask: null,
  things: [],
  voice: null,
  thread: null,
  files: [],
  mentions_me: false,
  agent: false,
  edited: false,
  deleted: false,
  happened: null,
  reactions: [],
  replies: null,
  sending: null,
  error: null,
  outbox_id: null,
  doubt: null,
  also: false,
  me: false,
  previews: [],
  forward: null,
  app: null,
  pinned: null,
  saved: false,
  reminder: null,
  ...more,
})

type Send = (payload: { id: string; text: string }) => Promise<{ message: Message | null }>

async function started(send: Send) {
  const { ChatModel } = await import('../src/model')
  let connection: (state: string) => void = () => {}
  let hear: (event: unknown) => void = () => {}
  const called: string[] = []
  const sent: { id: string; text: string }[] = []
  const there: Message[] = []
  const answers: Record<string, unknown> = {
    status,
    'conversation::list': { conversations: [] },
    'person::list': { people: [] },
    'machine::list': { machines: [], waiting: [] },
    'thread::list': { threads: [] },
  }
  const model = new ChatModel({
    browserId: 'b',
    on: (_: string, listener: (event: unknown) => void) => {
      hear = listener
      return () => {}
    },
    observe: () => () => {},
    addConnectionStateListener: (listener: (state: string) => void) => {
      connection = listener
      return () => {}
    },
    call: (id: string, payload: never) => {
      const name = id.replace('chat-client::', '')
      called.push(name)
      if (name === 'message::list' && !answers[name]) {
        return Promise.resolve({ messages: [...there], more_before: false, more_after: false })
      }
      if (name !== 'message::send') return Promise.resolve(answers[name] ?? {})
      sent.push(payload)
      return send(payload).then((answer) => {
        if (answer.message) there.push(answer.message)
        return answer
      })
    },
  } as never)
  model.subscribe(() => {})
  await vi.advanceTimersByTimeAsync(0)
  await model.open('c')
  const texts = () => (model.state.talks.c?.messages ?? []).map((m) => `${m.text}${m.sending ? ` (${m.sending})` : ''}`)
  const write = (text: string) => model.send({ conversation: 'c', thread: null, text, files: [] })
  return {
    model,
    sent,
    called,
    texts,
    write,
    answers,
    connect: (state: string) => connection(state),
    hear: (event: unknown) => hear(event),
  }
}
const kept = () => Object.keys(localStorage).length

beforeEach(() => {
  vi.resetModules()
  vi.useFakeTimers()
  vi.stubGlobal('localStorage', storage())
  vi.stubGlobal('sessionStorage', storage())
  vi.stubGlobal('document', {
    hasFocus: () => true,
    addEventListener() {},
    removeEventListener() {},
    visibilityState: 'visible',
  })
})

describe('an answer that also goes to the conversation', () => {
  it('waits in both, and says so to the worker', async () => {
    const { model, sent, texts } = await started(() => new Promise(() => {}))
    model.send({ conversation: 'c', thread: 'r', also: true, text: 'Both', files: [] })
    model.send({ conversation: 'c', thread: 'r', also: false, text: 'Only there', files: [] })
    await vi.advanceTimersByTimeAsync(0)
    expect(texts()).toEqual(['Both (waiting)'])
    expect(sent[0]).toMatchObject({ thread: 'r', also: true })
  })
})

describe('a question, a card and a voice message', () => {
  const ask = { question: 'When?', options: ['Thu', 'Fri'], several: false, count: true }
  const things = [{ kind: 'ticket', id: 'WEB-31' }] as never
  const voice = { file: 'f1', seconds: 8, peaks: [1, 2], words: 'Hello' }

  it('are on screen at once, and go to the worker as they are', async () => {
    const { model, sent } = await started(() => new Promise(() => {}))
    model.send({ conversation: 'c', thread: null, text: 'Look', files: [], ask, things, voice })
    await vi.advanceTimersByTimeAsync(0)
    expect(sent[0]).toMatchObject({ text: 'Look', files: [], ask, things, voice })
    const m = model.state.talks.c.messages[0]
    expect(m.said).toBe('Look')
    expect(m.ask).toMatchObject({ question: 'When?', count: true, answered: 0, waiting: [] })
    expect(m.ask?.options.map((o) => o.text)).toEqual(['Thu', 'Fri'])
    expect(m.things).toEqual(things)
    expect(m.voice).toMatchObject({ seconds: 8, words: 'Hello', file: { id: 'f1', mime: 'audio/wav' } })
    // The sound is one of its files, as in a message that the worker gives.
    expect(m.files.map((f) => f.id)).toEqual(['f1'])
  })

  it('are left out where there are none', async () => {
    const { sent, write } = await started(() => new Promise(() => {}))
    write('Hello')
    await vi.advanceTimersByTimeAsync(0)
    expect(Object.keys(sent[0]).sort()).toEqual(['conversation', 'files', 'id', 'text'])
  })

  it('an answer is shown with what the worker makes of it', async () => {
    const { model, answers, called } = await started(async () => ({ message: null }))
    const asked = (mine: boolean) =>
      message('q', {
        ask: {
          question: 'When?',
          several: false,
          count: false,
          options: [{ text: 'Thu', mine, my_number: null, people: mine ? [status.me] : [], total: 0 }],
          waiting: [],
          asked: 0,
          answered: mine ? 1 : 0,
        },
      })
    answers['message::list'] = { messages: [asked(false)], more_before: false, more_after: false }
    await model.latest('c')
    answers['message::answer'] = { message: asked(true) }
    await model.answer(model.state.talks.c.messages[0], { option: 0, on: true })
    expect(called).toContain('message::answer')
    expect(model.state.talks.c.messages[0].ask?.answered).toBe(1)
  })
})

it('goes to the first message since a day, else to the last one', async () => {
  const { model, answers } = await started(async () => ({ message: null }))
  answers['message::list'] = {
    messages: [message('a', { at: 10 }), message('b', { at: 20, seq: 2 }), message('d', { at: 40, seq: 3 })],
    more_before: false,
    more_after: false,
  }
  await model.since('c', 15)
  expect(model.state.talks.c?.focus?.id).toBe('b')
  await model.since('c', 50)
  expect(model.state.talks.c?.focus?.id).toBe('d')
})

describe('what was sent and is not there yet', () => {
  it('shows at once, and is forgotten once the worker has it', async () => {
    let answer: (value: { message: Message }) => void = () => {}
    const { sent, texts, write } = await started(
      () =>
        new Promise((ok) => {
          answer = ok
        }),
    )
    write('hello')
    expect(texts()).toEqual(['hello (waiting)'])
    expect(kept()).toBe(1)
    answer({ message: message(sent[0].id, { text: 'hello' }) })
    await vi.advanceTimersByTimeAsync(0)
    expect(texts()).toEqual(['hello'])
    expect(kept()).toBe(0)
  })

  it('goes out in its order, with the same id, when the connection is back', async () => {
    let away = true
    const { sent, texts, write, connect } = await started((p) =>
      away ? new Promise(() => {}) : Promise.resolve({ message: message(p.id, { text: p.text, seq: sent.length }) }),
    )
    connect('reconnecting')
    write('one')
    write('two')
    await vi.advanceTimersByTimeAsync(5_000)
    expect(texts()).toEqual(['one (waiting)', 'two (waiting)'])
    away = false
    connect('connected')
    await vi.advanceTimersByTimeAsync(0)
    expect(sent.map((s) => s.text)).toEqual(['one', 'one', 'two'])
    expect(sent[1].id).toBe(sent[0].id)
    expect(texts()).toEqual(['one', 'two'])
    expect(kept()).toBe(0)
  })

  it('is still there after a reload', async () => {
    const first = await started(() => new Promise(() => {}))
    first.write('before the reload')
    vi.resetModules()
    const { sent, texts } = await started((p) => Promise.resolve({ message: message(p.id, { text: p.text }) }))
    await vi.advanceTimersByTimeAsync(0)
    expect(sent.map((s) => s.text)).toEqual(['before the reload'])
    expect(texts()).toEqual(['before the reload'])
  })

  it('waits when the worker can not now, and stops when it says no', async () => {
    const answers: unknown[] = [
      { code: 'NOT_READY', message: 'starting' },
      { code: 'NOT_A_MEMBER', message: 'You are not in this channel' },
    ]
    const { model, sent, texts, write } = await started(() => Promise.reject(answers.shift()))
    write('hi')
    await vi.advanceTimersByTimeAsync(0)
    expect(texts()).toEqual(['hi (waiting)'])
    await vi.advanceTimersByTimeAsync(4_000)
    expect(texts()).toEqual(['hi (failed)'])
    await vi.advanceTimersByTimeAsync(20_000)
    expect(sent).toHaveLength(2)
    await model.discard(model.state.talks.c.messages[0])
    expect(texts()).toEqual([])
    expect(kept()).toBe(0)
  })

  it('is not lost to a page that was read before it', async () => {
    const { model, texts, write, answers } = await started((p) =>
      Promise.resolve({ message: message(p.id, { text: p.text }) }),
    )
    let read: (page: unknown) => void = () => {}
    answers['message::list'] = new Promise((ok) => {
      read = ok
    })
    const again = model.latest('c')
    write('meanwhile')
    await vi.advanceTimersByTimeAsync(0)
    read({ messages: [], more_before: false, more_after: false })
    await again
    expect(texts()).toEqual(['meanwhile'])
  })

  it('never goes out as somebody else', async () => {
    const first = await started(() => new Promise(() => {}))
    first.write('from ana')
    vi.resetModules()
    status.me = { name: 'bia', display_name: 'Bia' }
    try {
      const { sent, texts } = await started(() => new Promise(() => {}))
      expect(sent).toEqual([])
      expect(texts()).toEqual([])
    } finally {
      status.me = { name: 'ana', display_name: 'Ana' }
    }
  })
})

describe('what the other workers have', () => {
  it('is asked for once there are such workers, and gone with them', async () => {
    const { model, answers, called, hear } = await started(() => new Promise(() => {}))
    expect(called).not.toContain('thing::kinds')
    const kinds = [{ kind: 'ticket', name: 'Ticket', worker: 'Kanban', ready: true, why: '' }]
    answers['thing::kinds'] = { kinds }
    const can = { ...status.can, things: true }
    hear({ type: 'status', status: { ...status, can } })
    await vi.advanceTimersByTimeAsync(0)
    expect(model.state.kinds).toEqual(kinds)
    hear({ type: 'status', status: { ...status, can, online: false } })
    await vi.advanceTimersByTimeAsync(0)
    expect(called.filter((name) => name === 'thing::kinds')).toHaveLength(1)
    hear({ type: 'status', status })
    await vi.advanceTimersByTimeAsync(0)
    expect(model.state.kinds).toEqual([])
  })
})

describe('what the others and the worker say meanwhile', () => {
  it('tells of the next words once nobody takes them for the ones just sent', async () => {
    const { model, called } = await started(() => Promise.resolve({ message: message('x') }))
    const told = () => called.filter((name) => name === 'typing').length
    model.typing('c')
    expect(told()).toBe(1)
    model.stoppedTyping('c')
    model.typing('c')
    await vi.advanceTimersByTimeAsync(1_400)
    model.typing('c')
    expect(told()).toBe(1)
    await vi.advanceTimersByTimeAsync(700)
    model.typing('c')
    expect(told()).toBe(2)
  })

  it('keeps the chat while the worker starts again, and leaves it when it stands elsewhere', async () => {
    const { model, hear } = await started(() => Promise.resolve({ message: message('x') }))
    for (const stage of ['starting', 'connecting']) {
      hear({ type: 'status', status: { ...status, stage, online: false, me: null, team: null } })
      expect(model.state.status).toMatchObject({ stage: 'ready', online: false, me: status.me })
    }
    hear({ type: 'status', status })
    expect(model.state.status).toMatchObject({ stage: 'ready', online: true })
    hear({ type: 'status', status: { ...status, stage: 'removed' } })
    expect(model.state.status?.stage).toBe('removed')
  })
})

describe('another team on this machine', () => {
  it('shows nothing of the one before, nor what was asked of it', async () => {
    const { model, answers, hear } = await started(() => new Promise(() => {}))
    const ids = () => model.state.conversations?.map((c) => c.id) ?? null
    answers['conversation::list'] = { conversations: [{ id: 'c' }] }
    hear({ type: 'lists' })
    await vi.advanceTimersByTimeAsync(0)
    expect(ids()).toEqual(['c'])

    let late: (value: unknown) => void = () => {}
    answers['conversation::list'] = new Promise((ok) => {
      late = ok
    })
    hear({ type: 'lists' })
    answers['conversation::list'] = { conversations: [{ id: 'd' }] }
    hear({ type: 'status', status: { ...status, team: { id: 't2', name: 'Other' } } })
    expect(ids()).toBeNull()
    expect(model.state.talks).toEqual({})
    late({ conversations: [{ id: 'c' }] })
    await vi.advanceTimersByTimeAsync(0)
    expect(ids()).toEqual(['d'])
  })

  it('nothing stays when a machine that comes back to the page reads that it was turned away', async () => {
    const { model, answers, hear } = await started(() => new Promise(() => {}))
    answers['conversation::list'] = { conversations: [{ id: 'c' }] }
    hear({ type: 'lists' })
    await vi.advanceTimersByTimeAsync(0)
    answers.status = { ...status, stage: 'refused' }
    await model.refresh()
    expect(model.state.conversations).toBeNull()
  })

  it('a list that comes after this machine was turned away is not kept', async () => {
    const { model, answers, hear } = await started(() => new Promise(() => {}))
    let late: (value: unknown) => void = () => {}
    answers['conversation::list'] = new Promise((ok) => {
      late = ok
    })
    hear({ type: 'lists' })
    hear({ type: 'status', status: { ...status, stage: 'refused' } })
    late({ conversations: [{ id: 'c' }] })
    await vi.advanceTimersByTimeAsync(0)
    expect(model.state.conversations).toBeNull()
  })
})
