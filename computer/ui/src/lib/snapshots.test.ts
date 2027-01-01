// Run: node --test src/lib/snapshots.test.ts (Node >= 23.6 strips types).
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { afterEach, beforeEach, describe, it, mock } from 'node:test'
import type { Host } from '@iii-dev/console-ui'
import { type Choice, openQuestions } from './question.ts'
import { findReceivers, sendTo } from './receivers.ts'
import {
  claimSnapshot,
  filesOf,
  ON_SNAPSHOT_FUNCTION_ID,
  registerSnapshots,
  SNAPSHOTS_CLAIM_FUNCTION_ID,
  SNAPSHOTS_DONE_FUNCTION_ID,
  SNAPSHOTS_READ_FUNCTION_ID,
  SNAPSHOTS_WAITING_FUNCTION_ID,
  snapshotName,
} from './snapshots.ts'

const PICTURE = Uint8Array.from({ length: 10 }, (_, i) => 250 - i)

/** A worker that hands out four bytes at a time. */
interface Behaviour {
  waiting?: string[]
  mine?: boolean
  text?: string | null
  broken?: boolean
  deaf?: boolean
  /** Functions whose answer never comes: iii gives up after what the page asked for, or five minutes. */
  lost?: string[]
  /** Other workers' functions, as iii lists them. */
  functions?: Array<Record<string, unknown>>
  /** Why the receiver takes nothing. */
  refused?: string
  /** What the receiver's answer waits for. */
  slow?: Promise<void>
}
const BUGS = {
  function_id: 'bugs::snapshot',
  namespace: 'default',
  worker_name: 'bugs',
  metadata: { snapshot_receiver: { title: 'Bug reports' } },
}
function fakeWorker(options: Behaviour = {}) {
  const calls: Array<{ fn: string; input: Record<string, unknown>; timeoutMs?: number }> = []
  const call = async (fn: string, input: Record<string, unknown> = {}, how?: { timeoutMs?: number }) => {
    calls.push({ fn, input, timeoutMs: how?.timeoutMs })
    if (options.lost?.includes(fn)) {
      await new Promise((_, reject) => setTimeout(() => reject(new Error('timed out')), how?.timeoutMs ?? 300_000))
    }
    if (fn === SNAPSHOTS_WAITING_FUNCTION_ID) return { ids: options.waiting ?? [] }
    if (fn === SNAPSHOTS_CLAIM_FUNCTION_ID) {
      if (options.mine === false) return { snapshot: null }
      return {
        snapshot: {
          claim: 7,
          app: 'Notes',
          title: 'Shopping',
          mime: 'image/png',
          size: 10,
          text: options.text ?? null,
        },
      }
    }
    if (fn === SNAPSHOTS_READ_FUNCTION_ID) {
      assert.equal(input.claim, 7)
      const at = input.offset as number
      return { data: options.broken ? '' : Buffer.from(PICTURE.slice(at, at + 4)).toString('base64') }
    }
    if (fn === 'engine::functions::list') return { functions: options.functions ?? [] }
    if (fn === BUGS.function_id) {
      await options.slow
      // As the engine hands over what a worker threw: no Error.
      if (options.refused) throw { code: 'invocation_failed', message: options.refused }
      return {}
    }
    if (options.deaf) throw new Error('no answer')
    options.waiting = options.waiting?.filter((id) => id !== input.id)
    return { forgotten: true }
  }
  return { options, calls, names: () => calls.map((c) => c.fn), call: call as Host['iii']['call'] }
}

describe('a SnapShot’s name', () => {
  it('says the app and the window, fit for a file', () => {
    assert.equal(snapshotName({ app: 'Notes', title: 'Shopping' }), 'Notes – Shopping')
    assert.equal(snapshotName({ app: 'Code', title: 'src/lib: a\n<b>' }), 'Code – src lib a b')
    assert.equal(snapshotName({ app: 'Notes', title: 'Notes' }), 'Notes')
    assert.equal(snapshotName({ app: '', title: ' ' }), 'SnapShot')
    assert.equal(Array.from(snapshotName({ app: '🌱'.repeat(100), title: '' })).length, 80)
  })
})

describe('claiming one', () => {
  it('reads the picture to its end and adds the text', async () => {
    const worker = fakeWorker({ text: 'Bread' })
    const picture = await claimSnapshot(worker, 's1', 12.6)
    const files = picture && filesOf(picture)
    assert.deepEqual(
      files?.map((f) => [f.name, f.type]),
      [
        ['Notes – Shopping.png', 'image/png'],
        ['Notes – Shopping.txt', 'text/plain'],
      ],
    )
    assert.deepEqual(new Uint8Array(await (files as File[])[0].arrayBuffer()), PICTURE)
    assert.equal(await (files as File[])[1].text(), 'Bread')
    assert.deepEqual(worker.calls[0].input, { id: 's1', used_ms_ago: 13 })
    assert.deepEqual(
      worker.calls.slice(1).map((c) => c.input.offset),
      [0, 4, 8],
    )
    // A large part over a slow connection takes longer than any other answer.
    assert.deepEqual(
      worker.calls.map((c) => c.timeoutMs),
      [10_000, 30_000, 30_000, 30_000],
    )
  })

  it('leaves it to the page that got it, and gives up on a broken one', async () => {
    assert.equal(await claimSnapshot(fakeWorker({ mine: false }), 's1', undefined), null)
    await assert.rejects(claimSnapshot(fakeWorker({ broken: true }), 's1', undefined))
  })
})

describe('a console page', () => {
  const saved = { window: globalThis.window, document: globalThis.document, sessionStorage: globalThis.sessionStorage }
  let page: EventTarget & { location: { hash: string } }
  let stored: Map<string, string>
  beforeEach(() => {
    page = Object.assign(new EventTarget(), { location: { hash: '#/chat' } })
    stored = new Map()
    const sessionStorage = {
      getItem: (key: string) => stored.get(key) ?? null,
      setItem: (key: string, value: string) => void stored.set(key, value),
    }
    Object.assign(globalThis, { window: page, document: { hasFocus: () => false } })
    Object.defineProperty(globalThis, 'sessionStorage', { value: sessionStorage, configurable: true, writable: true })
    mock.timers.enable({ apis: ['setTimeout'] })
  })
  afterEach(() => {
    mock.timers.reset()
    Object.assign(globalThis, saved)
  })

  /** What is under way ends; the clock stands still but for `ms`. */
  const settled = async (ms = 0) => {
    if (ms > 0) mock.timers.tick(ms)
    for (let i = 0; i < 30; i++) await new Promise((resolve) => setImmediate(resolve))
  }
  function open(
    worker: ReturnType<typeof fakeWorker>,
    answer: 'composed' | 'unavailable' = 'composed',
    canAsk = false,
  ) {
    const drafts: File[][] = []
    let hear: (event: unknown) => void = () => {}
    let connection: (state: unknown) => void = () => {}
    let observed: unknown
    const host = {
      iii: {
        browserId: 'b1',
        call: worker.call,
        on: (_: string, handler: typeof hear) => {
          hear = handler
          return () => {
            hear = () => {}
          }
        },
        observe: (source: unknown, target: string) => {
          observed = [source, target]
          return () => {}
        },
        addConnectionStateListener: (listener: (state: unknown) => void) => {
          connection = listener
          listener('connected')
          return () => {}
        },
      },
      chat: {
        compose: (draft: { files?: File[]; submit?: boolean }) => {
          assert.equal(draft.submit, undefined, 'never sent')
          drafts.push(draft.files ?? [])
          return answer
        },
      },
    } as unknown as Host
    const end = registerSnapshots(host, canAsk)
    return {
      drafts,
      end,
      hear: (event: unknown) => hear(event),
      reconnect: () => connection('connected'),
      observed: () => observed,
    }
  }

  it('puts a new one into the draft and says so', async () => {
    const worker = fakeWorker()
    const { drafts, hear, observed } = open(worker)
    await settled()
    assert.deepEqual(observed(), [{ function_id: ON_SNAPSHOT_FUNCTION_ID }, 'iii::computer-ui::snapshot::b1'])
    hear({ id: 's1' })
    hear({ id: 's1' })
    await settled()
    assert.deepEqual(
      drafts.map((files) => files.length),
      [1],
    )
    assert.equal(worker.calls.at(-1)?.fn, SNAPSHOTS_DONE_FUNCTION_ID)
    assert.deepEqual(worker.calls.find((c) => c.fn === SNAPSHOTS_CLAIM_FUNCTION_ID)?.input, { id: 's1' })
  })

  it('takes those that waited, once its chat is on screen', async () => {
    const { drafts } = open(fakeWorker({ waiting: ['s1', 's2'] }))
    await settled()
    assert.equal(drafts.length, 0)
    await settled(1_500)
    assert.equal(drafts.length, 2)
  })

  it('asks again for one whose page vanished', async () => {
    const worker = fakeWorker({ mine: false })
    const { drafts, hear } = open(worker)
    hear({ id: 's1' })
    await settled(1_500)
    Object.assign(worker.options, { mine: true, waiting: ['s1'] })
    await settled(59_000)
    assert.equal(drafts.length, 0)
    await settled(500)
    assert.equal(drafts.length, 1)
  })

  it('puts it there once, also when the worker does not hear so', async () => {
    const worker = fakeWorker({ waiting: ['s1'], deaf: true })
    const { drafts } = open(worker)
    await settled(1_500)
    await settled(61_000)
    assert.equal(drafts.length, 1)
    worker.options.deaf = false
    await settled(61_000)
    assert.equal(drafts.length, 1)
    assert.deepEqual(worker.options.waiting, [])
  })

  it('says so again before the worker offers it to another page, and once for each', async () => {
    const worker = fakeWorker({ deaf: true })
    const { drafts, hear } = open(worker)
    await settled(1_500)
    hear({ id: 's1' })
    hear({ id: 's2' })
    await settled()
    worker.calls.length = 0
    for (let s = 0; s < 50; s += 10) await settled(10_000)
    const told = worker.names().filter((name) => name === SNAPSHOTS_DONE_FUNCTION_ID).length
    assert.ok(told >= 10 && told <= 20, `${told}`)
    worker.options.deaf = false
    await settled(9_000)
    await settled(1_000)
    worker.calls.length = 0
    await settled(10_000)
    assert.ok(!worker.names().includes(SNAPSHOTS_DONE_FUNCTION_ID), 'it knows now')
    assert.equal(drafts.length, 2)
  })

  it('says so again in time when the answer is lost, and gives up on a list that never comes', async () => {
    const worker = fakeWorker({ lost: [SNAPSHOTS_DONE_FUNCTION_ID, 'engine::functions::list'] })
    const { drafts, hear } = open(worker, 'composed', true)
    await settled(1_500)
    hear({ id: 's1' })
    await settled()
    await settled(5_000)
    assert.equal(drafts.length, 1)
    worker.calls.length = 0
    // The worker offers it to others a minute after it was read.
    for (let s = 5; s < 55; s += 10) await settled(10_000)
    assert.ok(worker.names().filter((name) => name === SNAPSHOTS_DONE_FUNCTION_ID).length >= 2)
    assert.equal(drafts.length, 1)
  })

  it('still says so after a reconnect, when the worker lists it no more', async () => {
    const worker = fakeWorker({ waiting: ['s1'], deaf: true })
    const { drafts, reconnect } = open(worker)
    await settled(1_500)
    worker.options.waiting = []
    worker.options.deaf = false
    worker.calls.length = 0
    reconnect()
    await settled(1_500)
    assert.ok(worker.names().includes(SNAPSHOTS_DONE_FUNCTION_ID))
    assert.equal(drafts.length, 1)
  })

  it('asks a second time after it opened, for one that a page before it held', async () => {
    const worker = fakeWorker()
    const { drafts } = open(worker)
    await settled(1_500)
    worker.options.waiting = ['s1']
    await settled(59_500)
    assert.equal(drafts.length, 1)
  })

  it('leaves them alone in a browser that a program drives', async () => {
    Object.defineProperty(globalThis.navigator, 'webdriver', { value: true, configurable: true })
    const worker = fakeWorker({ waiting: ['s1'] })
    open(worker).hear({ id: 's1' })
    await settled(1_500)
    Reflect.deleteProperty(globalThis.navigator, 'webdriver')
    assert.deepEqual(worker.names(), [])
  })

  it('says how long ago it was used, also after a reload', async () => {
    const worker = fakeWorker()
    stored.set('computer-ui:snapshots:used-at', String(Date.now() - 5_000))
    open(worker).hear({ id: 's0' })
    await settled()
    const before = worker.calls.find((c) => c.fn === SNAPSHOTS_CLAIM_FUNCTION_ID)?.input.used_ms_ago as number
    assert.ok(before >= 5_000 && before < 6_000, `${before}`)
    worker.calls.length = 0
    const { hear } = open(worker)
    page.dispatchEvent(new Event('pointerdown'))
    hear({ id: 's1' })
    await settled()
    const ago = worker.calls.find((c) => c.fn === SNAPSHOTS_CLAIM_FUNCTION_ID)?.input.used_ms_ago as number
    assert.ok(ago >= 0 && ago < 1000, `${ago}`)
  })

  it('keeps one waiting that no draft took', async () => {
    const worker = fakeWorker()
    open(worker, 'unavailable').hear({ id: 's1' })
    await settled()
    assert.ok(!worker.names().includes(SNAPSHOTS_DONE_FUNCTION_ID))
  })

  it('asks for none where no chat can show it, nor once it ended', async () => {
    for (const hash of ['#/worker/computer', '#/traces']) {
      page.location.hash = hash
      const alone = fakeWorker({ waiting: ['s1'] })
      const { hear } = open(alone)
      // Its settings, over it.
      page.location.hash = '#/configuration/computer'
      hear({ id: 's1' })
      await settled(1_500)
      assert.deepEqual(alone.names(), [])
    }
    page.location.hash = '#/chat'
    const worker = fakeWorker()
    const { end, hear } = open(worker)
    end()
    hear({ id: 's1' })
    page.dispatchEvent(new Event('focus'))
    await settled(61_000)
    assert.deepEqual(worker.names(), [])
  })

  const question = () => openQuestions()[0]
  const chosen = async (choice: Choice) => {
    question().choose(choice)
    await settled()
  }

  it('asks where it goes while a worker would take it, and sends it nowhere by itself', async () => {
    const worker = fakeWorker({ functions: [BUGS], text: 'Bread' })
    const { drafts, hear } = open(worker, 'composed', true)
    hear({ id: 's1' })
    await settled()
    assert.deepEqual(
      question().receivers.map((r) => [r.title, r.worker]),
      [['Bug reports', 'bugs']],
    )
    // This page alone has it now, for as long as the person needs.
    assert.equal(worker.names().at(-1), SNAPSHOTS_DONE_FUNCTION_ID)
    assert.ok(!worker.names().includes(BUGS.function_id))
    assert.equal(drafts.length, 0)

    worker.calls.length = 0
    const { choose, receivers } = question()
    choose(receivers[0])
    choose(receivers[0])
    choose('chat')
    await settled()
    assert.deepEqual(worker.names(), [BUGS.function_id], 'once')
    const { data, ...said } = worker.calls[0].input
    assert.deepEqual(said, {
      id: 's1',
      app: 'Notes',
      title: 'Shopping',
      mime: 'image/png',
      size: 10,
      offset: 0,
      text: 'Bread',
    })
    assert.deepEqual(Uint8Array.from(Buffer.from(data as string, 'base64')), PICTURE)
    choose('chat')
    assert.equal(drafts.length, 0, 'not into the chat as well')
    assert.equal(openQuestions().length, 0)
  })

  it('puts it into the chat, or nowhere, when the person says so', async () => {
    for (const [choice, files] of [
      ['chat', 1],
      ['away', 0],
    ] as const) {
      const worker = fakeWorker({ functions: [BUGS] })
      const { drafts, hear, end } = open(worker, 'composed', true)
      hear({ id: 's1' })
      await settled()
      await chosen(choice)
      assert.equal(drafts.length, files, choice)
      assert.ok(!worker.names().includes(BUGS.function_id), choice)
      assert.equal(openQuestions().length, 0)
      end()
    }
  })

  it('asks for each of two, also when the worker forgot them long ago', async () => {
    const worker = fakeWorker({ functions: [BUGS] })
    const { drafts, hear } = open(worker, 'composed', true)
    hear({ id: 's1' })
    hear({ id: 's2' })
    await settled()
    assert.equal(openQuestions().length, 2)
    worker.options.mine = false
    await settled(61_000)
    await chosen('chat')
    assert.equal(openQuestions().length, 1)
    await chosen('chat')
    assert.equal(drafts.length, 2)
  })

  it('says why a worker did not take it, and asks again', async () => {
    const worker = fakeWorker({ functions: [BUGS], refused: 'the disk is full' })
    const { drafts, hear } = open(worker, 'composed', true)
    hear({ id: 's1' })
    await settled()
    await chosen(question().receivers[0])
    assert.equal(question().problem, 'Bug reports did not say that it has it: the disk is full')
    assert.equal(question().busy, false)
    await chosen('chat')
    assert.equal(drafts.length, 1)
    assert.equal(openQuestions().length, 0)
  })

  it('puts one into the draft when the script ends before the answer', async () => {
    const worker = fakeWorker({ functions: [BUGS] })
    const { drafts, hear, end } = open(worker, 'composed', true)
    hear({ id: 's1' })
    await settled()
    end()
    assert.equal(openQuestions().length, 0)
    assert.equal(drafts.length, 1)
  })

  it('puts one into the draft that a worker refuses after the script ended', async () => {
    for (const [refused, files] of [
      ['the disk is full', 1],
      [undefined, 0],
    ] as const) {
      let answer = () => {}
      const slow = new Promise<void>((resolve) => {
        answer = resolve
      })
      const worker = fakeWorker({ functions: [BUGS], refused, slow })
      const { drafts, hear, end } = open(worker, 'composed', true)
      hear({ id: 's1' })
      await settled()
      await chosen(question().receivers[0])
      end()
      assert.equal(drafts.length, 0, 'the worker may still take it')
      answer()
      await settled()
      assert.equal(drafts.length, files)
      assert.equal(openQuestions().length, 0)
    }
  })

  it('leaves it to the next script when this one ends while it looks who takes one', async () => {
    const worker = fakeWorker({ functions: [BUGS] })
    let ending = () => {}
    const { call } = worker
    worker.call = (async (fn: string, input: Record<string, unknown>) => {
      if (fn === 'engine::functions::list') ending()
      return call(fn, input)
    }) as typeof call
    const { drafts, hear, end } = open(worker, 'composed', true)
    ending = end
    hear({ id: 's1' })
    await settled()
    assert.equal(openQuestions().length + drafts.length, 0)
    assert.ok(!worker.names().includes(SNAPSHOTS_DONE_FUNCTION_ID))
  })
})

describe('who takes one', () => {
  it('writes one file, also when it comes twice: the README’s worker', async () => {
    const readme = readFileSync(new URL('../../../README.md', import.meta.url), 'utf8')
    const code = readme.match(/```js\n([^`]*'bugs::snapshot'[\s\S]*?)```/)?.[1] ?? ''
    const files = new Map<string, Buffer>()
    let take: (input: unknown) => Promise<unknown> = async () => assert.fail('nothing registered')
    const iii = {
      registerFunction: (_: string, run: typeof take) => {
        take = run
      },
    }
    new Function('iii', 'writeFile', code)(iii, async (name: string, data: Buffer) => void files.set(name, data))
    const bytes = Uint8Array.from({ length: 600_000 }, (_, i) => i % 251)
    const picture = { app: 'Notes', title: '', mime: 'image/png', bytes, text: null }
    const receiver = { functionId: BUGS.function_id, title: 'Bug reports', worker: 'bugs' }
    const worker = { call: (_: string, input: unknown) => take(input) } as unknown as Host['iii']
    for (const id of ['s1', 's1', '../s2']) await sendTo(worker, receiver, id, picture)
    assert.deepEqual([...files.keys()], ['bug-s1.png', 'bug-s2.png'])
    assert.ok(files.get('bug-s1.png')?.equals(Buffer.from(bytes)))
  })

  it('is whoever says so with a title', async () => {
    const named = (function_id: string, title: unknown) => ({
      ...BUGS,
      function_id,
      metadata: { snapshot_receiver: { title } },
    })
    const functions = [
      named('z::take', 'Zoo'),
      BUGS,
      named('a::take', ' '),
      named('b::take', 7),
      named('long::take', `Two\nlines\u202e ${'x'.repeat(99)}`),
      { function_id: 'plain::fn', metadata: null },
      null,
    ]
    const found = await findReceivers(fakeWorker({ functions: functions as never }))
    assert.deepEqual(
      found.map((r) => r.functionId),
      ['bugs::snapshot', 'long::take', 'z::take'],
    )
    assert.ok(found[1].title.startsWith('Two lines x') && found[1].title.length === 40, found[1].title)
    const silent = {
      call: async () => {
        throw new Error('gone')
      },
    }
    assert.deepEqual(await findReceivers(silent as never), [])
  })

  it('gets a large one in parts, in order', async () => {
    const bytes = Uint8Array.from({ length: 1_300_000 }, (_, i) => i % 251)
    const worker = fakeWorker()
    const receiver = { functionId: BUGS.function_id, title: 'Bug reports', worker: 'bugs' }
    await sendTo(worker, receiver, 's1', { app: 'Notes', title: '', mime: 'image/jpeg', bytes, text: null })
    const got = worker.calls.map((c) => Buffer.from(c.input.data as string, 'base64'))
    assert.deepEqual(
      worker.calls.map((c) => c.input.offset),
      [0, 524_288, 1_048_576],
    )
    assert.ok(Buffer.concat(got).equals(Buffer.from(bytes)))
    assert.ok(!('text' in worker.calls[0].input))
  })
})
