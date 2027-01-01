import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const files: { finish: (file: unknown) => void; fail: (error: Error) => void; stop: AbortSignal }[] = []
vi.mock('../src/transfer', () => ({
  isPicture: () => false,
  upload: (_model: unknown, _conversation: string, _file: File, _progress: unknown, stop: AbortSignal) =>
    new Promise((finish, fail) => files.push({ finish, fail, stop })),
}))

const settle = () => new Promise((done) => setTimeout(done))
const info = (id: string) => ({ id, name: `${id}.pdf`, mime: 'application/pdf', size: 3 })
const model = { send: vi.fn(), stoppedTyping: vi.fn(), call: vi.fn(async (_: string, __?: unknown) => ({})) }
const dropped = () => model.call.mock.calls.filter(([name]) => name === 'file::drop').map(([, payload]) => payload)

async function load() {
  vi.resetModules()
  const drafts = await import('../src/drafts')
  return {
    ...drafts,
    add: (name: string) => drafts.addFile(model as never, 'c', 'c', undefined, new File(['abc'], name), null),
  }
}

beforeEach(() => {
  files.length = 0
  model.send.mockClear()
  model.call.mockClear()
  const store = new Map<string, string>()
  vi.stubGlobal('sessionStorage', {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => store.set(k, v),
    removeItem: (k: string) => store.delete(k),
  })
  vi.stubGlobal('window', { addEventListener() {}, removeEventListener() {} })
})

describe('a draft', () => {
  it('goes by itself once the files it was sent with are there', async () => {
    const { add, getDraft, sendDraft, setDraft } = await load()
    setDraft('c', (d) => ({ ...d, text: ' the report ' }))
    add('a.pdf')
    expect(sendDraft(model as never, 'c', 'c', undefined)).toBe(true)
    expect(model.send).not.toHaveBeenCalled()
    files[0].finish(info('a'))
    await settle()
    expect(model.send).toHaveBeenCalledWith({ conversation: 'c', thread: null, text: 'the report', files: [info('a')] })
    expect(getDraft('c')).toMatchObject({ text: '', files: [], sending: false })
  })

  it('waits for the person when a file did not make it', async () => {
    const { add, getDraft, sendDraft } = await load()
    add('a.pdf')
    add('b.pdf')
    sendDraft(model as never, 'c', 'c', undefined)
    files[0].finish(info('a'))
    files[1].fail(new Error('gone'))
    await settle()
    expect(model.send).not.toHaveBeenCalled()
    expect(getDraft('c')).toMatchObject({ sending: false, files: [{ error: null }, { error: 'Gone' }] })
  })

  it('sends a text that is too long as a file, which stays in the field until that is there', async () => {
    const { getDraft, setDraft, sendAsFile, lengthOf, MAX_TEXT } = await load()
    const text = 'x'.repeat(MAX_TEXT + 1)
    expect(lengthOf(text)).toBeGreaterThan(MAX_TEXT)
    expect(lengthOf(`${'🎉'.repeat(MAX_TEXT)} `)).toBe(MAX_TEXT)
    const set = (to: string) => setDraft('c', (d) => ({ ...d, text: to }))
    set(text)
    const refused = sendAsFile(model as never, 'c', 'c', undefined)
    files[0].fail(new Error('Gone'))
    await expect(refused).rejects.toThrow('Gone')
    expect(getDraft('c')).toMatchObject({ text, files: [] })

    const sent = sendAsFile(model as never, 'c', 'c', undefined)
    files[1].finish(info('text'))
    expect(await sent).toBe(true)
    expect(model.send).toHaveBeenLastCalledWith(expect.objectContaining({ text: '', files: [info('text')] }))
    expect(getDraft('c')).toMatchObject({ text: '', files: [] })

    // What was written on meanwhile is not sent, and not lost.
    set(text)
    const late = sendAsFile(model as never, 'c', 'c', undefined)
    set(`${text} and more`)
    files[2].finish(info('late'))
    expect(await late).toBe(false)
    expect(getDraft('c')).toMatchObject({ text: `${text} and more`, files: [] })
    expect(dropped()).toEqual([{ id: 'late' }])
  })

  it('stops the upload of a file that is taken out, and the worker keeps none that came all the same', async () => {
    const { add, getDraft, takeOut } = await load()
    add('a.pdf')
    takeOut(model as never, 'c', getDraft('c').files[0].key)
    expect(files[0].stop.aborted).toBe(true)
    expect(dropped()).toEqual([])
    files[0].finish(info('a'))
    await settle()
    expect(getDraft('c').files).toEqual([])
    expect(dropped()).toEqual([{ id: 'a' }])
  })

  it('lets the worker drop a file that is taken out, one of Storage too, and none that was sent', async () => {
    const { add, addAdded, getDraft, sendDraft, setDraft, takeOut } = await load()
    add('a.pdf')
    files[0].finish(info('a'))
    await settle()
    addAdded('c', info('plan') as never)
    setDraft('c', (d) => ({ ...d, sending: true }))
    model.call.mockRejectedValueOnce(new Error('no such function'))
    takeOut(model as never, 'c', 'added-plan')
    await settle()
    expect(dropped()).toEqual([{ id: 'plan' }])
    expect(getDraft('c')).toMatchObject({ files: [{ name: 'a.pdf' }], sending: false })
    sendDraft(model as never, 'c', 'c', undefined)
    await settle()
    expect(model.send).toHaveBeenCalledOnce()
    expect(dropped()).toHaveLength(1)
  })

  it('takes what was said at the caret, and never into a message that is open for change', async () => {
    const { getDraft, putWords, setDraft } = await load()
    setDraft('c', (d) => ({ ...d, text: 'Hello bye' }))
    expect(putWords('c', 'from me', 5)).toBe('Hello from me'.length)
    expect(getDraft('c').text).toBe('Hello from me bye')
    const editing = { message: { id: 'm', said: 'Friday at noon' } as never, text: 'Friday at noon' }
    setDraft('c', (d) => ({ ...d, editing }))
    putWords('c', 'at nine', Infinity)
    expect(getDraft('c')).toMatchObject({ text: 'Hello from me bye at nine', editing })
  })

  it('stays while a voice message goes, which goes to the conversation, too, when that was wanted', async () => {
    const { getDraft, sendVoice, setDraft } = await load()
    const voice = { file: 'f', seconds: 1, peaks: [], words: '' }
    setDraft('r', (d) => ({ ...d, text: 'later', also: true }))
    sendVoice(model as never, 'r', 'c', 'r', voice)
    expect(model.send).toHaveBeenLastCalledWith({
      conversation: 'c',
      thread: 'r',
      also: true,
      text: '',
      files: [],
      voice,
    })
    expect(getDraft('r')).toMatchObject({ text: 'later', also: false })
    sendVoice(model as never, 'r', 'c', 'r', voice)
    expect(model.send).toHaveBeenLastCalledWith(expect.objectContaining({ also: false }))
  })

  it('comes back after a reload, and says which file has to be attached again', async () => {
    const before = await load()
    before.setDraft('c', (d) => ({ ...d, text: 'half a thought' }))
    before.add('a.pdf')
    before.add('b.pdf')
    files[0].finish(info('a'))
    await settle()
    const { getDraft, sendDraft } = await load()
    expect(getDraft('c')).toMatchObject({
      text: 'half a thought',
      files: [
        { name: 'a.pdf', error: null, added: info('a') },
        { name: 'b.pdf', added: null },
      ],
    })
    expect(getDraft('c').files[1].error).toMatch(/Attach it again/)
    expect(sendDraft(model as never, 'c', 'c', undefined)).toBe(false)
  })
})

describe('a draft on two machines', () => {
  const PAUSE = 2_000
  const item = (text: string, thread: string | null = null) =>
    ({ conversation: 'c', title: 'launch', kind: 'open', thread, text, at: 1 }) as const
  const begin = async () => {
    const drafts = await load()
    const saved: { conversation: string; thread?: string; text: string; was?: string }[] = []
    const takes = async (draft: (typeof saved)[number]) => {
      saved.push(draft)
      return { text: draft.text }
    }
    drafts.savesDrafts(takes)
    drafts.placeDraft('c', 'c')
    drafts.placeDraft('t', 'c', 't')
    return {
      ...drafts,
      saved,
      takes,
      type: (text: string, key = 'c') => drafts.setDraft(key, (d) => ({ ...d, text })),
      text: (key = 'c') => drafts.getDraft(key).text,
      /** What the worker answers, asked just now. */
      take: (...items: ReturnType<typeof item>[]) => drafts.takeDrafts(items, drafts.readingDrafts()),
    }
  }
  beforeEach(() => void vi.useFakeTimers())
  afterEach(() => void vi.useRealTimers())

  it('goes out when the person pauses, and not with every key', async () => {
    const { type, saved } = await begin()
    type('O')
    await vi.advanceTimersByTimeAsync(PAUSE - 1)
    type('Olá')
    await vi.advanceTimersByTimeAsync(PAUSE - 1)
    expect(saved).toEqual([])
    await vi.advanceTimersByTimeAsync(1)
    type('in a thread', 't')
    await vi.advanceTimersByTimeAsync(PAUSE)
    expect(saved).toEqual([
      { conversation: 'c', text: 'Olá' },
      { conversation: 'c', thread: 't', text: 'in a thread' },
    ])
  })

  it('goes out at once when the page is left, and only what is not there', async () => {
    const { type, saved, saveDrafts } = await begin()
    type('half')
    saveDrafts()
    await vi.advanceTimersByTimeAsync(PAUSE)
    saveDrafts()
    expect(saved).toEqual([{ conversation: 'c', text: 'half' }])
  })

  it('shows here where nothing was written', async () => {
    const { take, text, saved } = await begin()
    take(item('from the desktop'), item('and this', 't'))
    expect([text(), text('t')]).toEqual(['from the desktop', 'and this'])
    take(item('from the desktop, longer'))
    expect([text(), text('t')]).toEqual(['from the desktop, longer', ''])
    await vi.advanceTimersByTimeAsync(PAUSE)
    expect(saved).toEqual([])
  })

  it('never takes the place of what is being written', async () => {
    const { type, take, text, saved } = await begin()
    type('mine')
    take(item('theirs'))
    take()
    expect(text()).toBe('mine')
    await vi.advanceTimersByTimeAsync(PAUSE)
    expect(saved).toEqual([{ conversation: 'c', text: 'mine' }])
    // Now both have it. Who paused is still writing; what comes a minute later is newer.
    take(item('theirs again'))
    expect(text()).toBe('mine')
    take(item('mine'))
    await vi.advanceTimersByTimeAsync(60_000)
    take(item('theirs again'))
    expect(text()).toBe('theirs again')
  })

  it('goes on with what they wrote there after it, at once', async () => {
    const { type, take, text } = await begin()
    type('see you')
    await vi.advanceTimersByTimeAsync(PAUSE)
    take(item('see you at ten'))
    expect(text()).toBe('see you at ten')
  })

  it('of other words stays on each machine, whoever sends first', async () => {
    const { type, take, text, saved, sendDraft } = await begin()
    type('mine')
    await vi.advanceTimersByTimeAsync(PAUSE)
    // The other machine wrote over it in the worker, and then sent its own.
    take(item('theirs'))
    take()
    expect(text()).toBe('mine')
    // This one sends its words: the draft of the other is not taken away from it.
    take(item('theirs, longer'))
    sendDraft(model as never, 'c', 'c', undefined)
    await vi.advanceTimersByTimeAsync(PAUSE)
    expect(saved).toEqual([{ conversation: 'c', text: 'mine' }])
    expect(text()).toBe('')
    // And it follows again.
    take(item('theirs, longer still'))
    expect(text()).toBe('theirs, longer still')
  })

  it('of other words is left alone after a reload, too', async () => {
    const before = await begin()
    before.type('mine')
    await vi.advanceTimersByTimeAsync(PAUSE)
    before.take(item('theirs'))
    const { take, text, saved, sendDraft } = await begin()
    take(item('theirs'))
    expect(text()).toBe('mine')
    sendDraft(model as never, 'c', 'c', undefined)
    await vi.advanceTimersByTimeAsync(PAUSE)
    expect(saved).toEqual([])
  })

  it('goes with the words that were sent from the other machine', async () => {
    const { type, take, text } = await begin()
    type('lunch?')
    await vi.advanceTimersByTimeAsync(PAUSE)
    take()
    expect(text()).toBe('')
  })

  it('does not go back to an answer from before it was saved', async () => {
    const { type, takeDrafts, readingDrafts, saveDraft, text } = await begin()
    type('one')
    await saveDraft('c')
    const since = readingDrafts()
    type('one two')
    await saveDraft('c')
    takeDrafts([item('one')], since)
    expect(text()).toBe('one two')
  })

  it('of the phone stays there when other words go from here', async () => {
    const { type, text, savesDrafts, sendDraft, take, saved } = await begin()
    type('mine')
    await vi.advanceTimersByTimeAsync(PAUSE)
    // The phone wrote at the same moment, and this page was not told.
    savesDrafts(async (draft) => {
      saved.push(draft)
      return { text: 'of the phone' }
    })
    sendDraft(model as never, 'c', 'c', undefined)
    await vi.advanceTimersByTimeAsync(PAUSE)
    expect(saved.at(-1)).toEqual({ conversation: 'c', text: '', was: 'mine' })
    // It is the phone's, and does not come into the field that was just emptied.
    take(item('of the phone'))
    expect(text()).toBe('')
  })

  it('stays when it could not go, and goes with the next connection', async () => {
    const { type, text, savesDrafts, saveDrafts, saved, takes, take } = await begin()
    savesDrafts(() => Promise.reject(new Error('away')))
    type('kept')
    await vi.advanceTimersByTimeAsync(PAUSE)
    take()
    expect(text()).toBe('kept')
    savesDrafts(takes)
    saveDrafts()
    expect(saved).toEqual([{ conversation: 'c', text: 'kept' }])
  })

  it('is known after a reload: what was the same may change, what was not stays', async () => {
    const before = await begin()
    before.type('same')
    await vi.advanceTimersByTimeAsync(PAUSE)
    before.type('only here', 't')
    const { take, text } = await begin()
    take(item('changed elsewhere'), item('changed elsewhere', 't'))
    expect([text(), text('t')]).toEqual(['changed elsewhere', 'only here'])
  })

  it('goes away on both when it is sent, and with the team nothing is told', async () => {
    const { type, sendDraft, saved, forgetDrafts, text } = await begin()
    type('hello')
    await vi.advanceTimersByTimeAsync(PAUSE)
    sendDraft(model as never, 'c', 'c', undefined)
    await vi.advanceTimersByTimeAsync(PAUSE)
    expect(saved.at(-1)).toEqual({ conversation: 'c', text: '', was: 'hello' })
    type('for nobody')
    forgetDrafts()
    await vi.advanceTimersByTimeAsync(PAUSE)
    expect([text(), saved.length]).toEqual(['', 2])
  })
})

describe('a question and cards in a draft', () => {
  const ask = { question: 'When?', options: ['Thu ', 'Fri'], several: false, count: false }
  const thing = { kind: 'ticket', id: 'WEB-31' } as never

  it('go with the words, and the next message begins without them', async () => {
    const { getDraft, hasDraft, sendDraft, setDraft } = await load()
    setDraft('c', (d) => ({ ...d, ask, things: [thing], also: true }))
    expect(hasDraft('c')).toBe(true)
    expect(sendDraft(model as never, 'c', 'c', 'r')).toBe(true)
    expect(model.send).toHaveBeenCalledWith({
      conversation: 'c',
      thread: 'r',
      also: true,
      text: '',
      files: [],
      ask: { ...ask, options: ['Thu', 'Fri'] },
      things: [thing],
    })
    expect(getDraft('c')).toMatchObject({ ask: null, askOf: null, things: [], also: false })
    expect(hasDraft('c')).toBe(false)
  })

  it('do not go while the question lacks something', async () => {
    const { getDraft, sendDraft, setDraft } = await load()
    setDraft('c', (d) => ({ ...d, text: 'Look', ask: { ...ask, options: ['Thu', ''] } }))
    expect(sendDraft(model as never, 'c', 'c', undefined)).toBe(false)
    expect(model.send).not.toHaveBeenCalled()
    expect(getDraft('c').text).toBe('Look')
  })

  it('wait for the person when the question can not be asked any more once the files are there', async () => {
    const { add, getDraft, sendDraft, setDraft } = await load()
    setDraft('c', (d) => ({ ...d, text: 'Look', ask }))
    add('a.pdf')
    expect(sendDraft(model as never, 'c', 'c', undefined)).toBe(true)
    setDraft('c', (d) => ({ ...d, ask: { ...ask, options: ['Thu', ''] } }))
    files[0].finish(info('a'))
    await settle()
    expect(model.send).not.toHaveBeenCalled()
    expect(getDraft('c')).toMatchObject({ sending: false, text: 'Look', files: [{ name: 'a.pdf' }] })
  })

  it('are there after a reload, and what is no question is not', async () => {
    const before = await load()
    before.setDraft('c', (d) => ({ ...d, ask, askOf: { text: 'Thu or Fri?', left: '' }, things: [thing] }))
    before.setDraft('d', (d) => ({ ...d, text: 'x', ask: { question: 3 } as never, things: [{}] as never }))
    const { getDraft } = await load()
    expect(getDraft('c')).toMatchObject({ ask, askOf: { text: 'Thu or Fri?' }, things: [thing] })
    expect(getDraft('d')).toMatchObject({ text: 'x', ask: null, things: [] })
  })

  it('are taken in once each, five at the most, which is said, and a file of Storage is a file', async () => {
    const { addAdded, addThing, getDraft } = await load()
    const card = (id: string, title = 'x') => ({ kind: 'ticket', id, title }) as never
    for (const id of ['1', '2', '3', '4', '5']) addThing('c', card(id))
    expect(() => addThing('c', card('6'))).toThrow('A message takes up to 5 cards. Take one out first.')
    addThing('c', card('2', 'newer'))
    expect(getDraft('c').things.map((t) => `${t.id} ${t.title}`)).toEqual(['1 x', '2 newer', '3 x', '4 x', '5 x'])
    addAdded('c', info('plan') as never)
    addAdded('c', info('plan') as never)
    expect(getDraft('c').files).toMatchObject([{ name: 'plan.pdf', progress: 1, error: null, added: { id: 'plan' } }])
  })

  it('leave a message that is changed meanwhile as it is', async () => {
    const { getDraft, sendDraft, setDraft } = await load()
    const editing = { message: { id: 'm', said: 'a' } as never, text: 'b' }
    setDraft('c', (d) => ({ ...d, text: 'x', editing }))
    expect(sendDraft(model as never, 'c', 'c', undefined)).toBe(true)
    expect(getDraft('c').editing).toEqual(editing)
  })
})
