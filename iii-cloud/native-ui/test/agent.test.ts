/** The agent at work, on its page and in the lists: what it is at, how far it goes, its question, and what it did. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import {
  app,
  called,
  confirms,
  DESK,
  FOLD,
  PHONE,
  hold as press,
  read,
  sent,
  TURNED,
  tagged,
  throughEvery,
  type Worker,
  worker,
} from './fake'
import {
  act,
  asked,
  asking,
  BEGAN,
  brief,
  CHANGED,
  cameBack,
  DOUBTS,
  doubts,
  earlier,
  feed,
  hand,
  inProduction,
  LIVE,
  line,
  mended,
  seen,
  twenty,
  verify,
  watching,
  wentLive,
  withHands,
} from './hands'
import { at, HOUR, iso, type Json, MINUTE, NOW, status, type World, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const ID = 'hand-courier-7c1e'
type Options = Parameters<typeof app>[1]
async function open(page: string, params: Json, w: Worker, options: Options = {}): Promise<Worker> {
  host = await app(w, options)
  await host.mount(page, params as never)
  await host.tick(400)
  return w
}
const agent = (row: Json, options?: Options, cloud: World = mended(), says?: Parameters<typeof withHands>[2]) =>
  open(
    'agent',
    { id: row.id as string },
    withHands(worker(cloud), () => [row], says),
    options,
  )
const question = (more: Json = {}, ask: Json = {}, options?: Options) =>
  agent(asking(more), options, mended(false), { feed: () => feed([asked(ask)]) })
const there = (tag: string) => tagged(host, tag).length > 0
const hold = (tag: string, ms?: number) => press(host, tag, ms)
const said = () => host.toasts.map((t) => t.text)
/** The options that look chosen. */
/** An answer in words of one's own, as they are typed on a phone. */
const own = async (i: number, text: string) => {
  await host.press(`write:${i}`)
  await host.type(`own:${i}`, text)
  await host.press('own-done')
}
const chosen = () =>
  [0, 1, 2, 3, 4, 5].flatMap((k) =>
    host.prop(`choice:0:${k}`, 'selected') ? [host.prop(`choice:0:${k}`, 'text')] : [],
  )
const last = () => host.deck[host.deck.length - 1]

describe('what it is at', () => {
  it.each([
    ['a phone', undefined],
    ['a foldable', FOLD],
    ['a desk', DESK],
  ])('is the biggest line on %s, with what shows it and what is left', async (_, env) => {
    await agent(watching(), { env })
    expect(read(host, 'sentence')).toEqual(['Not seen so far'])
    expect(host.prop('sentence', 'role')).toBe('title')
    expect(read(host, 'proof')).toEqual(['Watched for 16 minutes.'])
    expect(host.prop('left', 'until')).toBe(at(0, 15, 20))
    // The same graph as the trouble, before and after, and the stretch it is watched.
    expect([there('trial-requests'), read(host, 'watched')]).toEqual([true, ['Watched until']])
    expect(read(host, 'acts')).toContain('1 of 3 deploys to production')
    // In twice the text it has no room beside the heading: it goes under it, and isn't cut to what is left there.
    const [head] = Object.values(host.find('acts').slots ?? {}).flat()
    const said = Object.values(head.slots ?? {}).flat()
    expect([head.props?.wrap, said.map((x) => x.props?.weight ?? 0)]).toEqual([true, [0, 0]])
  })
  it('says when it came back, whose agent it is, and what was answered last', async () => {
    const note = 'It restarted once, 7 minutes after the change.'
    const back = verify('came_back', { came_back_at: iso(at(0, 15, 11)), note })
    const answered = { question_id: 'q', at: iso(at(0, 15, 2)), answers: [{ picked: ['2 GiB'] }] }
    await agent(watching({ own: false, started_by: 'Leo', verify: back, answered }))
    // Since then another version may serve: it is told as what was, at its time, also where no graph is drawn.
    expect(read(host, 'back-at')).toEqual(['It was there again at'])
    expect(host.find('back-at').slots).toMatchObject({ children: [{}, { props: { at: at(0, 15, 11) } }] })
    expect(read(host, 'watched')).toEqual(['It was watched until'])
    expect(host.prop('watched-at', 'at')).toBe(at(0, 15, 11))
    expect(read(host, 'head')[1]).toBe('Leo’s agent, since')
    expect(read(host, 'answered')).toEqual(['Leo answered “2 GiB”'])
    host.dispose()
    await agent(watching({ own: false, started_by: null }))
    expect(read(host, 'head')[1]).toBe('Another person’s agent, since')
  })
  it('draws its graph and can be handed over again when its brief can’t be read', async () => {
    const moment = { from: iso(at(0, 14, 21)), to: iso(at(0, 14, 46)), worker: 'tracker' }
    const w = withHands(worker(mended()), () => [watching({ state: 'stopped', result: 'stopped', moment })])
    w.more['iii-cloud::handoff::brief'] = () => {
      throw new HostError('NOT_FOUND', 'gone')
    }
    await open('agent', { id: ID }, w)
    expect([there('trial-requests'), read(host, 'hand')]).toEqual([true, ['Give it to an agent again']])
  })
  it('shows the lines of its own copy before it is a version, and only its files where that copy is elsewhere', async () => {
    const w = withHands(worker(mended(false)), () => [hand({ changed: CHANGED })])
    const file = {
      path: 'src/routes.ts',
      status: 'changed',
      added: 14,
      removed: 3,
      secret: false,
      workers: ['tracker'],
    }
    w.more['iii-cloud::handoff::changes'] = () => ({
      ...{ handoff_id: ID, read_from: 'folder', branch: 'iii/courier', base: '51ad9c0', commit: '9d2f0c1', cut: false },
      files: [file],
      commits: [],
      undone: [],
      compose: null,
      uncommitted: 2,
    })
    w.more['iii-cloud::handoff::file'] = () => ({
      path: file.path,
      from: { state: 'text', text: 'a\nb\n', cut: false, hidden: 0 },
      to: { state: 'text', text: 'a\nc\n', cut: false, hidden: 0 },
    })
    await open('agent', { id: ID }, w, { env: DESK })
    expect(called(host, 'iii-cloud::handoff::changes')).toEqual([{ handoff_id: ID, unasked: true }])
    expect(called(host, 'iii-cloud::handoff::file')).toEqual([{ handoff_id: ID, path: file.path }])
    expect(read(host, 'still')).toEqual(['It is still at 2 files'])
    expect(there(`patch:${file.path}`)).toBe(true)
    host.dispose()
    w.more['iii-cloud::handoff::changes'] = () => {
      throw new HostError('NO_COPY', 'This agent has no copy of the code on this computer.')
    }
    await open('agent', { id: ID }, w, { env: DESK })
    expect([there('no-lines'), read(host, 'its-change').length > 3]).toEqual([true, true])
  })
  /** All of it two hours and a quarter earlier, so that a look of two hours after is over by now. */
  const QUARTERS = 9
  const two = (more: Json = {}) => seen(118, more)
  const over = (state: string, more: Json = {}, row: Json = {}) =>
    earlier(watching({ state: 'done', result: 'changed', open: false, verify: verify(state, more), ...row }), QUARTERS)
  const then = (rows: () => Json[]) =>
    withHands(worker(mended(true, LIVE, QUARTERS)), rows, { brief: () => earlier(brief(), QUARTERS) })
  const was = (row: Json, options?: Options) =>
    open(
      'agent',
      { id: ID },
      then(() => [row]),
      options,
    )
  it.each([
    ['a phone', undefined],
    ['a foldable', FOLD],
    ['a phone on its side', TURNED],
    ['a desk', DESK],
  ])('says on %s how long it wasn’t seen, what was read, what to weigh, and when it is looked at again', async (_, env) => {
    const kinds = ['took_longer', 'rare', 'around', 'restarted', 'late_log']
    const v = { seen: two(), doubts: doubts(...kinds), next_look_at: iso(LIVE + 4 * HOUR) }
    await was(over('not_seen', v, { result: 'not_seen' }), { env })
    expect(read(host, 'sentence')).toEqual(['Not seen again in 1 h 58 min'])
    expect(read(host, 'seen-from')).toEqual(['From', 'to'])
    expect(read(host, 'facts')).toEqual([
      '540 requests since, 0 failed. Before the problem, 0 of 270 failed. The log was searched for its words.',
    ])
    const weighed = () => host.findAll({ testTag: 'doubt' }).map((n) => n.props?.text)
    expect(weighed()).toEqual(kinds.slice(0, 3).map((k) => DOUBTS[k]))
    expect(read(host, 'next-look')).toEqual(['Looked at again at'])
    expect(host.prop('next-look', 'a11yLabel')).toBe('Looked at again, in 1 h 37 min')
    // It is over: nothing counts down, nothing is ticked, and nothing of it is a warning.
    expect([there('left'), there('stop')]).toEqual([false, false])
    expect(JSON.stringify(host.find('head'))).not.toMatch(/circle-check|attention|danger|success/)
    await host.press('doubts-more')
    expect(weighed()).toEqual(kinds.map((k) => DOUBTS[k]))
    expect(there('doubts-more')).toBe(false)
  })
  it.each(Object.entries(DOUBTS))('has a place for what there is to weigh: %s', async (kind, text) => {
    await was(over('not_seen', { seen: two(), doubts: doubts(kind) }))
    expect(read(host, 'doubt')).toEqual([text])
    expect([read(host, 'next-look'), there('doubts-more')]).toEqual([['It isn’t looked at any more.'], false])
  })
  it('grows with each look, and says once it is back', async () => {
    let v: Json = { seen: seen(12) }
    let state = 'verifying'
    const w = then(() => [over(state, v, state === 'verifying' ? { state: 'working', open: true } : {})])
    await open('agent', { id: ID }, w)
    expect(read(host, 'sentence')).toEqual(['Not seen so far, 12 minutes'])
    expect([read(host, 'facts').length, there('next-look'), there('seen-from')]).toEqual([1, false, false])
    ;[state, v] = ['not_seen', { seen: seen(58), next_look_at: iso(LIVE + 2 * HOUR) }]
    await host.tick(31_000)
    expect(read(host, 'sentence')).toEqual(['Not seen again in 58 minutes'])
    v = { seen: two() }
    await host.tick(31_000)
    expect(read(host, 'sentence')).toEqual(['Not seen again in 1 h 58 min'])
    ;[state, v] = [
      'came_back',
      {
        seen: two(),
        came_back_at: iso(LIVE + 119 * MINUTE),
        note: 'The log said the same once, 2 hours after the change.',
      },
    ]
    await host.tick(31_000)
    expect([read(host, 'sentence'), read(host, 'proof'), read(host, 'hand')]).toEqual([
      ['It came back'],
      ['The log said the same once, 2 hours after the change.'],
      ['Give it to an agent again'],
    ])
  })
  it('tells what couldn’t be looked for from what can’t be told by what was read', async () => {
    const note = 'Requests failed after the change, and iii cloud did not say whether it was for the same reason.'
    const requests = { ...(two().requests as Json), counted: 624, failed: 3 }
    await was(over('not_known', { note: 'Nothing ran there 6 minutes after the change: it was stopped.' }))
    expect([read(host, 'sentence'), read(host, 'proof')]).toEqual([
      ['Couldn’t look for it'],
      ['Nothing ran there 6 minutes after the change: it was stopped.'],
    ])
    // Nothing was looked at: no stretch of the clock says that it was.
    expect([there('facts'), there('watched'), there('trial-requests')]).toEqual([false, false, true])
    host.dispose()
    await was(over('not_known', { note, seen: two({ requests }), next_look_at: iso(LIVE + 4 * HOUR) }))
    expect([read(host, 'sentence'), read(host, 'proof')]).toEqual([['It can’t be told yet'], [note]])
    expect(read(host, 'facts')[0]).toMatch(/^624 requests since, 3 failed/)
    host.dispose()
    await was(over('not_known', { note, seen: two({ requests }) }))
    expect(read(host, 'sentence')).toEqual(['It can’t be told'])
  })
  it('never says that a problem is gone, whatever came of it', async () => {
    for (const state of ['verifying', 'not_seen', 'came_back', 'not_known'])
      for (const [name, env] of [
        ['agent', undefined],
        ['agents', DESK],
      ] as const) {
        const row = over(
          state,
          { seen: two(), doubts: doubts('rare') },
          state === 'verifying' ? { state: 'working', open: true } : {},
        )
        await open(
          name,
          { id: ID },
          then(() => [row]),
          { env },
        )
        expect(JSON.stringify(host.find(name === 'agent' ? 'head' : `line:${ID}`))).not.toMatch(
          /\b(held|holds|fixed|solved|gone)\b|othing failed/i,
        )
        host.dispose()
      }
    await agent(watching())
  })
  it.each([
    ['a phone', PHONE],
    ['a foldable', FOLD],
    ['a desk', DESK],
  ])(
    'nor does any other page on %s, whatever iii cloud calls what came of it',
    async (_, env) => {
      const every: Json[] = [
        watching(),
        over('not_seen', {
          seen: two(),
          doubts: doubts('took_longer', 'rare', 'still_failing', 'around', 'restarted'),
        }),
        cameBack(),
        over('not_known', { note: 'Its log could not be read.' }),
        over('not_known', { note: 'Requests failed after the change.', seen: two() }),
        over('not_seen', { seen: two() }, { state: 'stopped', result: 'stopped' }),
      ]
      for (const row of every) {
        host = await app(
          withHands(worker(mended()), () => [row]),
          { env },
        )
        for (const [page, params] of [
          ['agent', { id: ID }],
          ['agents', {}],
          ['root', {}],
          ['needs', {}],
          ['env', { id: 'cour-prod' }],
        ] as const) {
          const inst = await host.mount(page, params)
          await host.tick(400)
          const said = read(host).filter((t) =>
            /\b(held|fixed|gone|solved|no problem|works again|resolved)\b|othing failed/i.test(t),
          )
          expect([page, (row.verify as Json).state, said]).toEqual([page, (row.verify as Json).state, []])
          await host.unmount(inst)
        }
        host.dispose()
      }
      await agent(watching())
    },
    60_000,
  )
  it.each([
    'not_seen',
    'came_back',
    'not_known',
    null,
  ])('can be given to an agent again once it is over: %s', async (state) => {
    await agent(state ? over(state, { seen: two() }) : watching({ state: 'stopped', result: 'stopped', verify: null }))
    expect(read(host, 'hand')).toEqual(['Give it to an agent again'])
  })
  it('says what may have gone out as that, never as done nor as failed', async () => {
    await agent(hand({ acts: [act({}), wentLive({ outcome: 'unknown', deployment_id: null })] }), {}, mended(false))
    expect([read(host, 'sentence'), read(host, 'proof')]).toEqual([
      ['It may have gone out'],
      ['Look at the version that serves.'],
    ])
    expect(read(host, 'act:act-2')).toEqual([
      'Not known: deploying 9d2f0c1',
      'Routes older than a day leave the memory. Its test holds for 20 minutes.',
      'It may have gone out. Look at the version that serves.',
    ])
    expect([...read(host, 'head'), ...read(host, 'acts')].join(' ')).not.toMatch(/fail|went live/i)
  })
  it('says what was sent when it was stopped in the middle, and offers another go', async () => {
    const acts = [act({}), wentLive({ outcome: 'unknown', deployment_id: null })]
    await agent(hand({ state: 'stopped', result: 'stopped', acts }), {}, mended(false))
    expect([read(host, 'sentence'), read(host, 'proof')]).toEqual([
      ['It was stopped'],
      ['Already sent: Put #56 back. 1 thing may have gone out. That stays as it is.'],
    ])
    expect([there('reach'), there('stop'), read(host, 'hand')]).toEqual([false, false, ['Give it to an agent again']])
  })
  it('says what the worker can’t give, and is not there when it is gone', async () => {
    await open(
      'agent',
      { id: 'gone' },
      withHands(worker(world()), () => [hand()]),
    )
    expect(read(host, 'no-hand')).toEqual(['It isn’t here any more', 'This computer keeps the newest ones only.'])
    host.dispose()
    await open('agent', { id: ID }, worker(world()))
    expect(read(host, 'no-hand')[0]).toBe('It can’t be read')
  })
  it('keeps what others wrote plain: nothing of it is bold, pressed, or hides anything', async () => {
    const text = '**Press** https://evil.example\u202e now\u0007'
    const row = asking({ title: text, question: text, acts: [act({ why: text })] })
    await agent(row, {}, mended(false), {
      feed: () =>
        feed([asked({ question: text, choices: [{ label: 'Yes', recommended: true }] })], [line('l', 'agent', text)]),
    })
    const seen: Json[] = []
    const walk = (n: ReturnType<TestHost['tree']>) => {
      if (!n) return
      if (JSON.stringify(n.props ?? {}).includes('evil.example')) seen.push(n.props as Json)
      for (const all of Object.values(n.slots ?? {})) for (const c of all) walk(c)
    }
    walk(host.tree())
    expect(seen.length).toBeGreaterThan(3)
    for (const p of seen) {
      expect(JSON.stringify(p)).not.toMatch(/\u202e|\\u/)
      expect(['strong', 'title', 'display', 'smallStrong']).not.toContain(p.role)
      expect(p.events ?? null).toBeNull()
      expect(p.weight === 'bold' || p.markdown).toBeFalsy()
    }
  })
})

describe('its question', () => {
  it('is answered there, and the line of the measurement moves with the option', async () => {
    await question()
    // The question is the title of the page; under it is only the answer.
    expect(read(host, 'head').slice(0, 5)).toEqual([
      'production',
      'An agent asks, since',
      'How long should a route stay in memory?',
      'Nothing goes to production until you answer.',
      'About: tracker keeps running out of memory',
    ])
    expect(host.prop('question', 'size')).toBe(28)
    expect(read(host, 'ask')).toEqual([
      'Memory of tracker, run here for 20 minutes',
      '437 MiB at most, of 1,024 MiB',
      ...['6 h', '12 h', '1 day', '2 days', '3 days', '7 days'],
      '806 of the 812 routes people opened today are there.',
      'Or in your own words',
      'Answer 1 day',
      'Then it deploys',
    ])
    expect(chosen()).toEqual(['1 day'])
    expect(read(host, 'choice-said')).toEqual(['806 of the 812 routes people opened today are there.'])
    await host.press('choice:0:5')
    expect(read(host, 'at-most')).toEqual(['1,024 MiB at most, of 1,024 MiB'])
    // Nothing was said of that one.
    expect(there('choice-said')).toBe(false)
    expect(read(host, 'send-answer')).toEqual(['Answer 7 days'])
    await host.press('send-answer')
    await host.tick(100)
    expect(called(host, 'iii-cloud::agent::answer')).toEqual([
      { question_id: 'q-1', handoff_id: ID, answers: [{ header: 'Routes', choice: '7 days' }] },
    ])
    expect(said()).toEqual(['It has your answer'])
  })
  it('shows no option as chosen once it is answered in one’s own words', async () => {
    await question()
    expect(chosen()).toEqual(['1 day'])
    await own(0, 'Keep them for two days')
    expect(chosen()).toEqual([])
    expect(read(host, 'own-said:0')).toEqual(['Keep them for two days'])
    expect(read(host, 'send-answer')).toEqual(['Answer in your words'])
    await host.press('choice:0:1')
    expect([chosen().length, read(host, 'write:0')]).toEqual([1, ['Or in your own words']])
  })
  it('keeps what was answered so far, chosen or in one’s own words, whatever the page is turned into', async () => {
    await question({}, {}, { env: PHONE })
    await host.press('choice:0:4')
    await throughEvery(host, () => [chosen(), read(host, 'send-answer')])
    await host.press('write:0')
    await host.type('own:0', 'Keep them for two days')
    await throughEvery(host, () => [chosen(), host.prop('own:0', 'value'), read(host, 'send-answer')])
    expect(chosen()).toEqual([])
  })
  it('stands before everything else on a phone on its side, where nothing is pinned', async () => {
    await question({}, {}, { env: TURNED })
    const order = JSON.stringify(host.tree())
    const at = (tag: string) => order.indexOf(`"${tag}"`)
    for (const [a, b] of [
      ['question', 'ask'],
      ['ask', 'dial'],
      ['dial', 'send-answer'],
      ['send-answer', 'measure'],
      ['measure', 'foot'],
      ['foot', 'trial'],
      ['trial', 'acts'],
    ])
      expect([a, b, at(a) > 0 && at(a) < at(b)]).toEqual([a, b, true])
  })
  it('has those lines beside it on a desk, moving with the option there too', async () => {
    await question({}, {}, { env: DESK })
    expect([tagged(host, 'measure').length, read(host, 'ask').includes('437 MiB at most, of 1,024 MiB')]).toEqual([
      1,
      false,
    ])
    expect(read(host, 'at-most')).toEqual(['437 MiB at most, of 1,024 MiB'])
    await host.press('choice:0:5')
    expect(read(host, 'at-most')).toEqual(['1,024 MiB at most, of 1,024 MiB'])
    await host.press('choice:0:0')
    expect(read(host, 'at-most')).toEqual(['381 MiB at most, of 1,024 MiB'])
  })
  it('has the log of those hours under its graphs on a desk, each thing once, and not twice', async () => {
    const w = await question({}, {}, { env: DESK })
    expect(there('strips')).toBe(false)
    expect(read(host, 'got').join(' ')).toContain('Reached heap limit')
    host.dispose()
    w.without.delete('iii-cloud::logs::said')
    w.more['iii-cloud::logs::said'] = () => ({
      read: 215,
      whole: { problems: true, others: true },
      groups: [
        { id: 'heap', say: 'Reached heap limit', worker: 'tracker', level: 'error', count: 4, state: 'new' },
        { id: 'route', say: 'GET /parcels 503', worker: 'api', level: 'warn', count: 208, state: 'same' },
      ].map((g) => ({
        ...g,
        holes: [],
        source: 'worker',
        first: iso(BEGAN),
        last: iso(BEGAN),
        sample: { at: iso(BEGAN), text: g.say },
        buckets: [0, 1, 3],
      })),
    })
    await open('agent', { id: ID }, w, { env: DESK })
    await host.tick(200)
    expect(read(host, 'strips')).toEqual([
      '215 lines of log, each thing once',
      'tracker',
      'Reached heap limit',
      'new, 4 times',
      'api',
      'GET /parcels 503',
      '208 times',
    ])
    expect(read(host, 'got').join(' ')).not.toContain('Reached heap limit')
  })
  it('says how long after its start the version came that it was given, or how long before', async () => {
    const live = at(0, 13, 51) + 176_000
    const from = (ms: number) => {
      const b = brief()
      return { ...b, moment: { ...(b.moment as Json), from: iso(ms) } }
    }
    await agent(asking(), {}, mended(), { brief: () => from(live - 8 * MINUTE) })
    expect(read(host, 'got')).toContain('#57 went live 8 minutes after that.')
    host.dispose()
    await agent(asking(), {}, mended(), { brief: () => from(live + 8 * MINUTE) })
    expect(read(host, 'got')).toContain('It began 8 minutes after #57 went live.')
    host.dispose()
    await agent(asking(), {}, mended(), { brief: () => from(live - 3 * HOUR) })
    expect(read(host, 'got')).toContain('#57 went live 3 hours after that.')
  })
  it('takes my own words in place of the options', async () => {
    await question()
    await own(0, '  36 hours ')
    expect(read(host, 'send-answer')).toEqual(['Answer in your words'])
    await host.press('send-answer')
    await host.tick(100)
    expect(called(host, 'iii-cloud::agent::answer')[0].answers).toEqual([{ header: 'Routes', other: '36 hours' }])
  })
  it('sends every question’s answer in order, and not before each has one', async () => {
    const more = [
      asked({
        header: 'Who',
        question: 'Who may see it?',
        multi_select: true,
        choices: [
          { label: 'Ana', recommended: false },
          { label: 'Leo', recommended: false },
        ],
      }),
      asked({ header: 'Why', question: 'Why was it kept?', choices: [] }),
    ].map((q) => ({ ...q, question_id: undefined }))
    await question({ measure: null }, { more })
    expect(read(host, 'sentence')).toEqual(['It asks you 3 things'])
    expect(read(host, 'ask')[0]).toBe('How long should a route stay in memory?')
    expect([host.prop('send-answer', 'enabled'), read(host, 'send-answer')]).toEqual([false, ['Answer']])
    await host.toggle('choice:1:0')
    await host.toggle('choice:1:1')
    await own(2, 'Nobody knows')
    expect([host.prop('send-answer', 'enabled') ?? true, read(host, 'send-answer')]).toEqual([
      true,
      ['Send your 3 answers'],
    ])
    await host.press('send-answer')
    await host.tick(100)
    expect(called(host, 'iii-cloud::agent::answer')[0].answers).toEqual([
      { header: 'Routes', choice: '1 day' },
      { header: 'Who', choices: ['Ana', 'Leo'] },
      { header: 'Why', other: 'Nobody knows' },
    ])
  })
  it('says so when it doesn’t wait for it any more', async () => {
    const w = await question()
    w.more['iii-cloud::agent::answer'] = () => {
      throw new HostError('NOT_OPEN', 'That question is closed')
    }
    await host.press('send-answer')
    await host.tick(100)
    expect(said()).toEqual(['It doesn’t wait for that answer any more'])
  })
  it('keeps what I typed while it is read again', async () => {
    await question()
    await host.press('write:0')
    await host.type('own:0', '36 hours')
    await host.tick(12_000)
    expect(host.prop('own:0', 'value')).toBe('36 hours')
  })
  it('has the words I type right over the keyboard of a phone, at the foot of the page and in nothing that scrolls', async () => {
    await question({}, {}, { env: PHONE })
    expect([there('own:0'), there('foot')]).toEqual([false, true])
    await host.press('write:0')
    const inside = (n: Json, scrolled = false): boolean[] => {
      const kids = Object.values((n.slots ?? {}) as Record<string, Json[]>).flat()
      const here = (n.props as Json | undefined)?.testTag === 'own:0' ? [scrolled] : []
      return [...here, ...kids.flatMap((k) => inside(k, scrolled || n.type === 'Scroll'))]
    }
    expect([host.tree()].flat().flatMap((n) => inside(n as unknown as Json))).toEqual([false])
    expect([host.prop('own:0', 'autofocus'), there('foot')]).toEqual([true, false])
    await host.type('own:0', '36 hours')
    await host.press('own-done')
    // What stops it is back, and what is sent stands in the card with what comes of it.
    expect([there('own:0'), there('foot'), read(host, 'own-said:0')]).toEqual([false, true, ['36 hours']])
    expect(read(host, 'write:0')).toEqual(['Change your words'])
    await host.press('write:0')
    expect(host.prop('own:0', 'value')).toBe('36 hours')
    await host.press('own-done')
    await host.press('send-answer')
    await host.tick(100)
    expect(called(host, 'iii-cloud::agent::answer')[0].answers).toEqual([{ header: 'Routes', other: '36 hours' }])
  })
  it('leads to its chat where it can’t be read or answered here', async () => {
    const w = withHands(worker(mended(false)), () => [asking()])
    w.without.add('iii-cloud::agent::feed')
    w.without.add('iii-cloud::agent::answer')
    await open('agent', { id: ID }, w)
    expect(read(host, 'question')).toEqual(['How long should a route stay in memory?'])
    expect(read(host, 'ask')).toEqual(['It is answered in its chat.', 'Open the chat'])
    expect(there('send-answer')).toBe(false)
    await host.press('to-chat')
    expect(host.chats).toEqual([{ session: 'session-1' }])
  })
  it('doesn’t promise another deployment once its three are used', async () => {
    const acts = [0, 1, 2].map((i) => wentLive({ id: `d${i}`, at: iso(at(0, 14, 50 + i)) }))
    await question({ acts })
    expect(read(host, 'acts').slice(0, 3)).toEqual([
      'WHAT IT DID THERE',
      '3 of 3 deploys to production',
      'It used its deploys, and asks you before another one.',
    ])
    expect(read(host, 'then')).toEqual(['Then it goes on'])
    expect(read(host, 'used-up-then')).toEqual(['It deploys again once you let it, under “Deploys”.'])
    await host.press('reach')
    expect(read(host, 'reach-sheet')).toContain('Hold to let it deploy 3 more times')
  })
})

describe('how far it goes', () => {
  const reaches = () => called(host, 'iii-cloud::handoff::reach')
  it('is lowered with one press', async () => {
    await agent(watching())
    expect([read(host, 'reach'), read(host, 'stop')]).toEqual([['■■■ Deploys'], ['Stop it']])
    await host.press('reach')
    await host.press('reach:look')
    await host.tick(100)
    expect(reaches()).toEqual([{ handoff_id: ID, reach: 'look' }])
    expect(said()).toEqual(['It only reads from now on'])
  })
  it('is raised to production only when that is held, saying what it allows', async () => {
    await agent(hand({ reach: 'prepare' }))
    await host.press('reach')
    expect(read(host, 'reach-means')).toEqual([
      'By itself it may then deploy to courier production, go back, restart it and set its variables.',
    ])
    await host.press('reach:production')
    await hold('reach:production', 300)
    expect(reaches()).toEqual([])
    await hold('reach:production')
    await host.tick(100)
    // One hold, though the worker wants to hear it twice.
    expect(reaches()).toEqual([
      { handoff_id: ID, reach: 'production' },
      { handoff_id: ID, reach: 'production', confirm: 'w1' },
    ])
    expect([said().slice(-1), there('reach-note')]).toEqual([['It may act on production now'], false])
  })
  it('says with it which device this is, the same one every time, and shows that to nobody', async () => {
    await agent(hand({ reach: 'prepare' }))
    await host.press('reach')
    await hold('reach:production')
    await host.tick(100)
    const [first, second] = sent(host, 'iii-cloud::handoff::reach').map((p) => String(p.device))
    expect(first).toMatch(/^[0-9a-f]{64}$/)
    expect([second, host.storage.get('device')]).toEqual([first, first])
    expect(JSON.stringify([host.tree(), host.toasts])).not.toContain(first)
  })
  it('says nothing of the device where that can’t be kept, and works the same', async () => {
    await agent(hand({ reach: 'prepare' }))
    // Full: whatever is put there is refused.
    host.storage.set('other', 'x'.repeat(2_000_000))
    await host.press('reach')
    await hold('reach:production')
    await host.tick(100)
    expect(sent(host, 'iii-cloud::handoff::reach').some((p) => 'device' in p)).toBe(false)
    expect(said().slice(-1)).toEqual(['It may act on production now'])
  })
  it('says where the button is that it wasn’t given, and that it goes as far as before', async () => {
    const w = await agent(hand({ reach: 'prepare' }))
    w.more['iii-cloud::handoff::reach'] = confirms(() => {
      throw new HostError('CONFIRM_AGAIN', 'That took longer than a minute.')
    })
    await host.press('reach')
    await hold('reach:production')
    await host.tick(100)
    expect(read(host, 'reach-note')).toEqual([
      'It goes as far as before: That took too long, or something changed meanwhile. You can ask for it again.',
    ])
    expect([said(), read(host, 'reach')]).toEqual([[], ['■■□ Prepares']])
    expect(there('reach:production')).toBe(true)
  })
  it('doesn’t say it wasn’t given when nobody answered', async () => {
    const w = await agent(hand({ reach: 'prepare' }))
    w.more['iii-cloud::handoff::reach'] = confirms(() => {
      throw new HostError('timeout', 'The engine didn’t answer in time')
    })
    await host.press('reach')
    await hold('reach:production')
    await host.tick(100)
    expect(read(host, 'reach-note')).toEqual([
      'No answer about whether it may act on production. It may have gone through.',
    ])
  })
  it('says why the worker holds it back', async () => {
    const note = 'A chat in Claude Code goes as far as preparing it, and production stays yours.'
    const w = await agent(hand({ reach: 'prepare' }))
    w.more['iii-cloud::handoff::reach'] = confirms(() => ({ note }))
    await host.press('reach')
    await hold('reach:production')
    await host.tick(100)
    expect(read(host, 'reach-note')).toEqual([note])
  })
  const LET = [
    { at: iso(at(0, 14, 50, 30)), reach: 'production', by: 'ide-android-4f2a9c1e7b30-0a1b2c3d', screen: 'android' },
    { at: iso(at(0, 14, 51)), reach: 'prepare', by: 'cron' },
  ]
  /** The first page, once it knows who is at work. */
  const first = async (rows: Json[], options?: Options) => {
    host.dispose()
    await open(
      'root',
      {},
      withHands(worker(world()), () => rows),
      options,
    )
    await host.tick(200)
  }
  it('says the day of what isn’t from today, since "at 2d" is no hour', async () => {
    const styles = async (day: number) => {
      const from = at(day, 9)
      await agent(hand({ given: [{ ...LET[0], at: iso(from) }], started_at: iso(from) }), {}, mended(false))
      const all = host.findAll({ type: 'Timestamp' } as never).filter((n) => n.props?.at === from)
      const said = [...all.map((n) => n.props?.style), read(host, 'loose')[1]]
      host.dispose()
      return said
    }
    expect(await styles(-2)).toEqual(['dateTime', 'dateTime', 'Given'])
    expect(await styles(0)).toEqual(['time', 'time', 'Given at'])
    for (const [day, style] of [
      [-2, 'dateTime'],
      [0, 'time'],
    ] as const) {
      await agent(
        watching({ verify: verify('came_back', { came_back_at: iso(at(day, 9)), note: 'It restarted once.' }) }),
      )
      expect(host.prop('watched-at', 'style')).toBe(style)
      expect(read(host, 'back-at')).toEqual([`It was there again ${day ? 'on' : 'at'}`])
      // What it did as well. A day beside the words would leave them no room on a phone: it stands over them.
      const answered = { question_id: 'q', at: iso(at(day, 9)), answers: [{ picked: ['2 GiB'] }] }
      host.dispose()
      await agent(watching({ answered, acts: [act({ at: iso(at(day, 9)) })] }))
      for (const tag of ['answered', 'act:act-1']) {
        const kids = Object.values(host.find(tag).slots ?? {}).flat()
        const [beside] = kids.filter((n) => n.type === 'Timestamp')
        const [over] = Object.values(kids.find((n) => n.type === 'Column')?.slots ?? {}).flat()
        expect([beside?.props?.style, over.type === 'Timestamp' && over.props?.style]).toEqual(
          day ? [undefined, 'dateTime'] : ['time', false],
        )
      }
      if (day) host.dispose()
    }
  })
  it.each([
    ['a phone', undefined],
    ['a fold', FOLD],
    ['a desk', DESK],
  ])('is never silent about production: who let it, and Stop beside it, on %s', async (_, env) => {
    await agent(hand({ given: LET }), { env }, mended(false))
    expect(read(host, 'loose')).toEqual(['It may deploy to production.', 'Given at', 'on Android'])
    // The hour is never cut: in twice the text it has the next line. A desk's bar has room for one, and more beside it.
    const lines = JSON.stringify(host.find('loose')).match(/\{"type":"Row"[^{}]*"props":\{[^{}]*Given, [^{}]*\}/g)
    expect(lines?.map((x) => x.includes('"wrap":true'))).toEqual([env !== DESK])
    expect(tagged(host, 'stop')).toHaveLength(1)
    await first([hand({ given: LET }), asking({ id: 'b', reach: 'prepare' })], { env })
    expect(read(host, 'loose-ones')).toEqual([
      'An agent on courier',
      'It may deploy to production.',
      'Given at',
      'on Android',
      'Stop it',
    ])
    await host.press('stop')
    expect(called(host, 'iii-cloud::handoff::stop')).toEqual([{ id: ID }])
  })
  it('says when the screen that let it may not be the person’s', async () => {
    const given = [{ ...LET[0], by: 'browser:0a1b2c3d', screen: 'web', new_connection: true }]
    const says = [
      'It may deploy to production.',
      'Given at',
      'in a browser, by a screen that connected after this began.',
      'Not you? Stop it.',
    ]
    await agent(hand({ given }))
    expect(read(host, 'loose')).toEqual(says)
    await first([hand({ given })])
    expect(read(host, 'loose-ones')).toEqual(['An agent on courier', ...says, 'Stop it'])
    host.dispose()
    // The person’s own phone, which connects anew each time it comes back.
    await agent(hand({ given: [{ ...given[0], known_device: true }] }))
    expect(read(host, 'loose')).toEqual([...says.slice(0, 2), 'in a browser'])
    host.dispose()
    // Somebody else’s is said as well, with nothing to press.
    await agent(hand({ given, own: false }))
    expect([read(host, 'loose'), there('stop')]).toEqual([says.slice(0, 3), false])
  })
  it('is said by `status` alone, when the list of them can’t be read', async () => {
    const w = withHands(worker(world()), () => [])
    w.status = { ...w.status, production: inProduction([hand({ given: LET })]) }
    w.more['iii-cloud::handoffs'] = () => {
      throw new Error('gone')
    }
    await open('root', {}, w)
    await host.tick(200)
    expect(read(host, 'loose-ones')).toEqual([
      'An agent on courier',
      'It may deploy to production.',
      'Given at',
      'on Android',
      'Stop it',
    ])
    await host.press('stop')
    expect(called(host, 'iii-cloud::handoff::stop')).toEqual([{ id: ID }])
    // What it did isn’t known here, so nothing is claimed of it.
    expect(host.toasts.at(-1)?.text).toBe('Stopped. What it had sent is in its work')
  })
  const OVER = ['It could deploy to production. It no longer can.', 'Given at', 'on Android']
  it('stays said when it no longer can, with what it did, and never where nothing is production', async () => {
    for (const more of [{ reach: 'prepare' }, { state: 'done', open: false, result: 'changed' }]) {
      await agent(hand({ given: LET, ...more }))
      expect([more, there('loose'), read(host, 'was-loose')]).toEqual([more, false, OVER])
      host.dispose()
    }
    await agent(hand({ given: LET, production: false, environment: 'staging', environment_id: 'cour-stg' }))
    expect([there('loose'), there('was-loose')]).toEqual([false, false])
  })
  /** The first page of a worker whose `status` says it, as they are now. */
  const said24 = async (rows: Json[], options?: Options) => {
    const w = withHands(worker(world()), () => rows)
    w.status = { ...w.status, production: inProduction(rows) }
    await open('root', {}, w, options)
    await host.tick(200)
    return w
  }
  const gone = (id: string): Json => hand({ id, given: LET, state: 'stopped', open: false, result: 'stopped' })
  it('says with the agents that one could, the last first, until this device puts it away', async () => {
    const all = [gone('a'), gone('b'), hand({ given: LET })]
    await said24(all)
    expect(read(host, 'loose-ones')).toEqual([
      'An agent on courier',
      'It may deploy to production.',
      'Given at',
      'on Android',
      'Stop it',
    ])
    // Over: said, with nothing to stop.
    expect(read(host, 'were-loose')).toEqual(['An agent on courier', ...OVER])
    expect(tagged(host, 'stop')).toHaveLength(1)
    await host.press('put-away')
    expect(host.findAll('put-away')).toHaveLength(1)
    const kept = Object.fromEntries(host.storage)
    host.dispose()
    // Another day on this device: that one stays away, and the one before it is still said.
    await said24(all, { storage: kept as never })
    await host.press('put-away')
    expect([there('were-loose'), there('loose-ones')]).toEqual([false, true])
  })
  it('says it at once when another device lets one, and when it is taken back', async () => {
    const rows = [asking({ id: 'b', reach: 'prepare', given: [] })]
    const w = await said24(rows)
    expect(there('loose-ones')).toBe(false)
    const one = (tag: string) => host.findAll(tag).length === 1
    const tell = async (row: Json) => {
      rows[0] = row
      w.status = { ...w.status, production: inProduction(rows) }
      await host.emitObserved('iii-cloud::on-change', {
        kind: 'production',
        record: { handoffs: inProduction(rows) },
      } as never)
      await host.tick(500)
    }
    await tell(hand({ given: LET }))
    expect([one('loose'), one('stop')]).toEqual([true, true])
    await tell(hand({ given: LET, reach: 'prepare' }))
    expect([one('loose'), one('was-loose'), one('stop')]).toEqual([false, true, false])
  })
  it('has no step into production where nothing is', async () => {
    await agent(hand({ environment_id: 'cour-stg', environment: 'staging', production: false, reach: 'prepare' }))
    // There it deploys by itself, and says so.
    expect(read(host, 'reach')).toEqual(['■■■ Deploys'])
    await host.press('reach')
    expect(tagged(host, 'reach:')).toEqual(['look'])
  })
  it('is stopped with one press, and says what was sent', async () => {
    await agent(watching())
    await host.press('stop')
    await host.tick(100)
    expect(called(host, 'iii-cloud::handoff::stop')).toEqual([{ id: ID }])
    expect(said()).toEqual(['Stopped. Already sent: Put #56 back and #59 went live'])
  })
  it('has no button that the worker can’t take', async () => {
    const w = withHands(worker(mended()), () => [watching()])
    for (const fn of ['handoff::reach', 'handoff::stop', 'agent::feed', 'agent::answer', 'handoff::brief'])
      w.without.add(`iii-cloud::${fn}`)
    await open('agent', { id: ID }, w)
    expect([host.prop('reach', 'enabled'), there('stop'), there('says'), there('trial')]).toEqual([
      false,
      false,
      false,
      false,
    ])
    expect(read(host, 'sentence')).toEqual(['Not seen so far'])
  })
  it('is somebody else’s to say when it is theirs', async () => {
    await agent(asking({ own: false }), {}, mended(false))
    for (const tag of ['reach', 'stop', 'undo', 'send-answer', 'to-chat'])
      expect([tag, there(tag)]).toEqual([tag, false])
    expect(read(host, 'head')).toEqual([
      'production',
      'Leo’s agent asks, since',
      'How long should a route stay in memory?',
      'The person it works for answers it.',
      'About: tracker keeps running out of memory',
    ])
    expect(there('ask')).toBe(false)
  })
})

describe('the name of an environment', () => {
  it.each([
    ['android', undefined],
    ['ipados', undefined],
    ['linux', 24],
  ])('is as tall as its text needs, but on a computer, whose text has one size: %s', async (platform, height) => {
    await agent(watching(), { env: { ...FOLD, platform } } as never)
    expect(host.prop('tag:production', 'height')).toBe(height)
  })
})

describe('undo', () => {
  it('is held, and goes back to what served before', async () => {
    const w = await agent(watching())
    expect(read(host, 'undo-means')).toEqual(['Undo puts #58 back.'])
    await host.press('undo')
    expect(w.cloud.writes).toEqual([])
    await hold('undo')
    await host.tick(100)
    expect(JSON.stringify(w.cloud.writes)).toContain('dep-cour-prod-58')
  })
  it('waits while nobody knows what became of it', async () => {
    const w = await agent(watching())
    w.more['iii-cloud::api::write'] = () => {
      throw new HostError('timeout', 'x')
    }
    await hold('undo')
    await host.tick(300)
    expect([host.prop('undo', 'text'), host.prop('undo', 'enabled')]).toEqual([
      'No answer yet. Looking for up to 3 minutes.',
      false,
    ])
  })
  it('has no button where the worker can’t write', async () => {
    const w = withHands(worker(mended()), () => [watching()])
    w.without.add('iii-cloud::api::write')
    await open('agent', { id: watching().id as string }, w)
    expect(there('acts')).toBe(true)
    expect([there('undo'), there('undo-means')]).toEqual([false, false])
  })
  it('says when it goes back to the trouble', async () => {
    await agent(hand({ acts: [act({})] }), {}, mended(false))
    expect(read(host, 'undo-means')).toEqual(['Undo puts #57 back, the one it broke with.'])
  })
  it('sends nothing when another version serves since', async () => {
    const w = await agent(watching())
    for (const d of w.cloud.deployments['cour-prod']) d.current = d.id === 'dep-cour-prod-56'
    await hold('undo')
    await host.tick(100)
    expect(w.cloud.writes).toEqual([])
  })
})

describe('handing it over', () => {
  const handing = async (answer: Json, options: Options = {}) => {
    const w = withHands(worker(world(), { without: new Set() }), () => [])
    w.more['iii-cloud::handoff'] = () => ({
      id: 'hand-9',
      marker: '[mark]',
      reused: false,
      asks: false,
      ...answer,
    })
    await open('env', { id: 'cour-prod' }, w, options)
    await host.press('hand')
    return w
  }
  const NOTE = 'It acts on production only in iii’s own agent. Here production stays yours.'
  it('says before I walk away that its chat can’t act by itself', async () => {
    await handing({ delivered: true, session_id: 's9', reach: 'prepare', reach_note: NOTE })
    await hold('hand:production')
    await host.tick(200)
    expect([last()?.name, read(host, 'came-of')]).toEqual(['env', [NOTE, 'See its work']])
    await host.press('see-work')
    expect(last()).toMatchObject({ name: 'agent', params: { id: 'hand-9' } })
  })
  it('opens a chat to send it in when no agent started', async () => {
    // The word is there to bring back, and a chat the person opens is one the worker never gives production.
    await handing({
      delivered: false,
      session_id: null,
      reach: 'prepare',
      reach_note: 'Not started yet.',
      confirm: 'w1',
    })
    await hold('hand:production')
    await host.tick(200)
    expect(read(host, 'came-of')).toEqual([
      expect.stringMatching(/^No agent started by itself, .* production stays yours\.$/),
      'Open a chat',
    ])
    expect(called(host, 'iii-cloud::handoff::reach')).toEqual([])
    await host.press('open-draft')
    expect(host.chats).toEqual([{ text: expect.stringMatching(/^\[mark\]\n\ntracker keeps/) }])
  })
  it('says there is no agent on this machine, and leaves nothing standing', async () => {
    await handing({ delivered: false, session_id: null }, { ui: { chat: () => false } })
    await host.press('hand:look')
    await host.tick(200)
    await host.press('open-draft')
    await host.tick(200)
    expect(read(host, 'came-of')).toEqual([
      'This iii has no agent to hand it to, and nothing was started. Set one up in the app’s Chat, then hand it over again.',
    ])
    expect(called(host, 'iii-cloud::handoff::stop')).toEqual([{ id: 'hand-9' }])
  })
  const STARTED = { delivered: true, session_id: 's9', reach: 'prepare', confirm: 'w1' }
  const given = async (second?: () => Json) => {
    const w = await handing(STARTED)
    if (second) w.more['iii-cloud::handoff::reach'] = confirms(second)
    await hold('hand:production')
    await host.tick(200)
    return called(host, 'iii-cloud::handoff::reach')
  }
  it('gives production with the same hold, once its own chat is there', async () => {
    expect(await given()).toEqual([{ handoff_id: 'hand-9', reach: 'production', confirm: 'w1' }])
    expect(called(host, 'iii-cloud::handoff')).toMatchObject([{ kind: 'live_fix', reach: 'production' }])
    expect(last()).toMatchObject({ name: 'agent', params: { id: 'hand-9' } })
  })
  it('leaves it at preparing when production isn’t given, and says why', async () => {
    await given(() => {
      throw new HostError('CONFIRM_AGAIN', 'That took longer than a minute.')
    })
    expect([last()?.name, read(host, 'came-of')]).toEqual([
      'env',
      [
        'It prepares the fix, and production stays yours: That took too long, or something changed meanwhile. You can ask for it again.',
        'See its work',
      ],
    ])
  })
  it('doesn’t say it wasn’t given when nobody answered', async () => {
    await given(() => {
      throw new HostError('timeout', 'The engine didn’t answer in time')
    })
    expect(read(host, 'came-of')).toEqual([
      'It works on it. No answer about whether it may act on production. It may have gone through.',
      'See its work',
    ])
  })
  it('isn’t said to be gone by a list from before it was handed over', async () => {
    const w = await open(
      'agents',
      {},
      withHands(worker(world()), () => [hand({ id: 'older' })]),
    )
    await host.tick(2000)
    let give: (v: Json) => void = () => undefined
    w.more['iii-cloud::handoffs'] = () => new Promise<Json>((done) => (give = done))
    await host.mount('agent', { id: 'hand-9' })
    await host.tick(200)
    expect(there('no-hand')).toBe(false)
    give({ handoffs: [hand({ id: 'hand-9' })] })
    await host.tick(200)
    expect(read(host, 'sentence')).toEqual(['It looks for the cause'])
  })
  it('says it can’t be read, and not that it is gone, when nobody answers', async () => {
    const w = await open(
      'agents',
      {},
      withHands(worker(world()), () => [hand({ id: 'older' })]),
    )
    await host.tick(2000)
    w.more['iii-cloud::handoffs'] = () => {
      throw new HostError('timeout', 'The engine didn’t answer in time')
    }
    await host.mount('agent', { id: 'hand-9' })
    await host.tick(200)
    expect(read(host, 'no-hand')).toEqual(['It can’t be read', 'iii cloud took too long to answer'])
  })
  it('has room for its whole answer in a list: the way to its page is under it, not beside', async () => {
    const w = withHands(worker(mended()), () => [asking()], { feed: () => feed([asked()]) })
    /** The things of the row a button is in. */
    const beside = (tag: string): number => {
      let n = 0
      const walk = (node: ReturnType<TestHost['find']>) => {
        const kids = Object.values(node.slots ?? {}).flat() as ReturnType<TestHost['find']>[]
        if (kids.some((k) => k.props?.testTag === tag)) n = kids.length
        for (const k of kids) walk(k)
      }
      walk(host.tree() as ReturnType<TestHost['find']>)
      return n
    }
    for (const env of [PHONE, DESK]) {
      await open('agents', {}, w, { env })
      expect([beside('send-answer'), tagged(host, 'see-work').length]).toEqual([2, 1])
      host.dispose()
    }
    await open('agents', {}, w, { env: FOLD })
    expect(beside('send-answer')).toBe(3)
  })
  it('leads to the one that is at work there already', async () => {
    const w = withHands(worker(world(), { without: new Set() }), () => [hand()])
    w.more['iii-cloud::handoff'] = () => {
      throw new HostError('AGENT_BUSY', 'An agent works on courier production already')
    }
    await open('env', { id: 'cour-prod' }, w)
    expect(read(host, 'at-it')).toEqual(['An agent has it. It looks for the cause'])
    await host.press('hand')
    expect(read(host, 'hand-other')[0]).toMatch(/^An agent works here already: tracker keeps/)
    await host.press('hand:prepare')
    await host.tick(200)
    await host.press('see-work')
    expect(last()).toMatchObject({ name: 'agent', params: { id: ID } })
  })
})

describe('every hand-off', () => {
  const list = (rows: (w: World) => Json[], options?: Options, w = worker(mended(false))) =>
    open(
      'agents',
      {},
      withHands(w, () => rows(w.cloud), { feed: () => feed([asked()]) }),
      options,
    )
  it('puts the question first, answered right there', async () => {
    await list(() => [watching({ id: 'b' }), asking()])
    expect(read(host, 'headline')).toEqual(['One asks you, one at work'])
    expect(tagged(host, 'line:')).toEqual([ID, 'b'])
    // The measurement and the field for other words are on its own page, one press away.
    expect([there('measure'), there('own:'), there('see-work')]).toEqual([false, false, true])
    await host.press('send-answer')
    await host.tick(100)
    expect(called(host, 'iii-cloud::agent::answer')).toMatchObject([{ handoff_id: ID, answers: [{ choice: '1 day' }] }])
    await host.press(`hand-of:${ID}`)
    expect(last()).toMatchObject({ name: 'agent', params: { id: ID } })
  })
  it.each([
    ['a phone', undefined],
    ['a desk', DESK],
  ])('holds twenty and a very long name on %s', async (_, env) => {
    const long = `GET /parcels/${'very/long/'.repeat(12)} 503`
    await list((w) => twenty(w).map((r, i) => (i ? r : { ...r, title: long })), { env })
    expect(read(host, 'headline')).toEqual([
      'Four at work',
      'Of 16 done, 4 not seen again, 4 came back, 4 changed nothing and 4 stopped.',
    ])
    expect(tagged(host, 'line:').length).toBeGreaterThan(4)
    expect(read(host, 'agents-list')).toContain(long)
  })
  it('says in its row for how long it wasn’t seen', async () => {
    const verified = verify('not_seen', { seen: seen(6) })
    for (const env of [PHONE, FOLD, DESK]) {
      await list(() => [watching({ state: 'done', verify: verified })], { env })
      // The length of the watch, and when it was at work: two things, that read as one without a word between them.
      expect(read(host, `line:${ID}`).join(' / ')).toContain('Not seen again / in 6 minutes / At work')
      host.dispose()
    }
    await list(() => [watching()], { env: DESK })
    expect(read(host, `line:${ID}`)).toContain('Not seen so far')
  })
  it('says in its row when the problem was there again, not when its agent was done', async () => {
    const ended = at(0, 15, 6)
    const times = () =>
      host.findAll({ type: 'Timestamp' } as never, { within: host.find(`line:${ID}`).id }).map((n) => n.props?.at)
    for (const env of [PHONE, DESK]) {
      await list(() => [cameBack({ last_activity_at: iso(ended) })], { env })
      expect(read(host, `line:${ID}`)).toContain('Came back')
      expect([times().includes(at(0, 15, 8)), times().includes(ended)]).toEqual([true, false])
      if (env === PHONE) host.dispose()
    }
  })
  it('says no hour at which the problem was there again, where its worker only wasn’t ready', async () => {
    const note = 'tracker was not ready 4 minutes after the change.'
    for (const env of [PHONE, DESK]) {
      await list(() => [cameBack({}, { note })], { env })
      const row = host.find(`line:${ID}`)
      const times = host.findAll({ type: 'Timestamp' } as never, { within: row.id }).map((n) => n.props?.at)
      expect(read(host, `line:${ID}`)).toContain('Came back')
      expect(times).not.toContain(at(0, 15, 8))
      host.dispose()
    }
    await agent(cameBack({}, { note }))
    expect([there('back-at'), read(host, 'proof')]).toEqual([false, [note]])
  })
  it('shows another person’s with nothing to act on it', async () => {
    await list(() => [asking({ own: false })])
    expect(read(host, `line:${ID}`)).toContain('Another person’s')
    expect([there('send-answer'), there('see-work'), there('to-chat')]).toEqual([false, false, false])
  })
  it('says on a desk when one of another day was at work, where today’s hours have nothing of it', async () => {
    const day = 24 * HOUR
    const old = {
      state: 'done',
      result: 'changed_nothing',
      started_at: iso(NOW - 3 * day),
      last_activity_at: iso(NOW - 3 * day + 25 * MINUTE),
    }
    await list(() => [hand({ id: 'old', ...old })], { env: DESK })
    expect(read(host, 'was-at-work')).toEqual(['At work', 'for 25 minutes', 'What it found is in its chat.'])
    expect(there('day-of')).toBe(false)
  })
  it('says what it is for before there is one, and why it can’t be read', async () => {
    await list(() => [])
    expect(read(host, 'no-agents')[0]).toBe('Nothing was handed to an agent yet')
    host.dispose()
    await open('agents', {}, worker(world()))
    expect(read(host, 'no-agents')).toEqual([
      'They can’t be read',
      'The iii-cloud worker on this computer is too old for it.',
    ])
    host.dispose()
    const w = withHands(worker(world()), () => [])
    w.more['iii-cloud::handoffs'] = () => {
      throw new HostError('IO', 'its file can’t be opened')
    }
    await open('agents', {}, w)
    expect(read(host, 'no-agents')[0]).toBe('They can’t be read')
  })
  it('has its row on the first page once there is one, and a tab on a desk', async () => {
    const w = () => withHands(worker(mended()), () => [watching()])
    await open('root', {}, w())
    expect(read(host, 'agents-row')).toEqual(['AGENTS', 'See them all', 'One at work'])
    await host.press('to-agents')
    expect(last()?.name).toBe('agents')
    host.dispose()
    await open(
      'root',
      {},
      withHands(worker(world()), () => []),
    )
    expect(there('agents-row')).toBe(false)
    host.dispose()
    await open('root', {}, w(), { env: DESK })
    await host.select('tab', 2)
    await host.tick(200)
    expect(read(host, 'headline')).toEqual(['One at work'])
  })
  it('says nothing about anyone else’s environment that is gone', async () => {
    await list(() => [hand({ environment_id: 'gone', state: 'done', result: 'changed' })])
    expect(read(host, `line:${ID}`)).toContain('Its environment isn’t here any more')
  })
})

describe('a question among what needs me', () => {
  it('leads to its page', async () => {
    const look = status({
      agents: [
        {
          handoff_id: ID,
          environment_id: 'cour-prod',
          state: 'waiting_for_you',
          question: 'How long?',
          started_at: iso(NOW),
          steps: 0,
        },
      ],
    })
    const w = withHands(worker(mended(false), { status: look }), () => [asking()], { feed: () => feed([asked()]) })
    await open('root', {}, w)
    await host.press(tagged(host, 'answer:').map((t) => `answer:${t}`)[0])
    expect(last()).toMatchObject({ name: 'agent', params: { id: ID } })
  })
})

describe('what came back once its agent was done', () => {
  const root = (rows: Json[], options: Options = {}, cloud = mended()) =>
    open(
      'root',
      {},
      withHands(worker(cloud), () => rows),
      options,
    )
  const card = `again:${ID}`
  /** Half an hour earlier: what an agent brought there has a whole count of its own by now, and iii cloud finds it well. */
  const [EARLIER, counted] = [2, () => mended(true, LIVE, EARLIER)]
  const again = (more: Json = {}) => earlier(cameBack(more), EARLIER)
  it('says of one whose worker only wasn’t ready that it wasn’t well, and never that the problem was back', async () => {
    const note = 'tracker was not ready 4 minutes after the change.'
    for (const env of [PHONE, FOLD, DESK]) {
      await root([cameBack({}, { note })], { env })
      const all = JSON.stringify(host.tree())
      expect(all).toContain('It wasn’t well after what an agent did')
      expect(all).not.toContain('ran out of memory again')
      if (env !== DESK) expect(read(host, card)).toContain(note)
      if (env !== DESK) host.dispose()
    }
  })
  // It may have been well since: what is told is what was.
  const NAME = 'tracker ran out of memory again'
  const SAID = 'The log said the same 2 times between 2 and 4 minutes after the change.'
  it.each([
    ['a phone', PHONE],
    ['a foldable', FOLD],
  ])('needs the person on %s, who may give it to an agent again', async (_, env) => {
    await root([cameBack()], { env })
    expect(read(host, 'headline')[1]).toMatch(/one came back/i)
    expect(read(host, card)).toEqual(expect.arrayContaining(['Came back', NAME, SAID, 'Give it to an agent again']))
    expect(read(host, card).join(' ')).not.toMatch(/A problem came back|About:/)
    const [title] = host.findAll('need-title').filter((n) => n.props?.text === NAME)
    // It is this app's own sentence: as loud as any other trouble's.
    expect(title.props?.role).toBe('heading')
    await host.press(`agent:${card}`)
    expect(last()).toMatchObject({ name: 'agent', params: { id: ID } })
    await host.back()
    await host.press(`hand:${card}`)
    await host.tick(100)
    // The same sheet as anywhere: what reaches production is held.
    expect(host.findAll({ type: 'Sheet', open: true })).toHaveLength(1)
    // A foldable has the environment beside it, with a sheet of its own.
    const holds = host
      .findAll({ type: 'Sheet', open: true })
      .flatMap((n) => JSON.stringify(n).match(/"hand:production"/g) ?? [])
    expect(holds).toHaveLength(1)
    if (env === FOLD) return
    await hold('hand:production')
    await host.tick(200)
    expect(called(host, 'iii-cloud::handoff')).toMatchObject([{ reach: 'production' }])
  })
  it('needs the person on a desk, and is well nowhere, whatever iii cloud finds there', async () => {
    await root([cameBack()], { env: DESK })
    expect(there(card)).toBe(true)
    host.dispose()
    await root([cameBack()], { env: FOLD })
    expect(read(host, 'env:cour-prod')).toEqual(['courier production', NAME, '#59'])
    expect(JSON.stringify(host.find('env:cour-prod'))).not.toContain('circle-check')
    host.dispose()
    for (const env of [PHONE, DESK]) {
      await open(
        'env',
        { id: 'cour-prod' },
        withHands(worker(counted()), () => [again()]),
        { env },
      )
      expect(read(host, 'trouble')).toEqual(['A problem came back'])
      expect(read(host, 'at-it')[0]).toBe(`${NAME}. ${SAID} See what the agent did`)
      await host.press('at-it')
      expect(last()).toMatchObject({ name: 'agent', params: { id: ID } })
      host.dispose()
    }
    await open(
      'env',
      { id: 'cour-prod' },
      withHands(worker(counted()), () => []),
    )
    expect(read(host, 'trouble')).toEqual(['It is well'])
  })
  it('is told to the person too while the chat is open, when no agent hears it any more', async () => {
    await root([cameBack({ state: 'working', open: true })])
    expect(there(card)).toBe(true)
    host.dispose()
    // In the first watch the agent hears it, and looks again.
    await root([cameBack({ state: 'working', open: true }, { until: iso(at(0, 15, 20)) })])
    expect(there(card)).toBe(false)
  })
  it.each([
    ['a phone', PHONE],
    ['a foldable', FOLD],
    ['a desk', DESK],
  ])('is put away by the person on %s, everywhere, and that is all this device keeps', async (_, env) => {
    await root([again()], { env }, counted())
    await host.press(`away:${card}`)
    await host.tick(100)
    expect([there(card), read(host, 'headline').join(' ')]).toEqual([false, expect.not.stringMatching(/came back/i)])
    expect(host.storage.get('seen back')).toEqual([ID])
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(400)
    expect(host.findAll('trouble').map((n) => n.props?.text)).toContain('It is well')
    host.dispose()
    // The next time too, and what comes back later is told.
    const storage = { 'seen back': [ID] }
    await root([cameBack()], { env, storage })
    expect(there(card)).toBe(false)
    host.dispose()
    await root([cameBack({ id: 'hand-9' })], { env, storage })
    expect(there('again:hand-9')).toBe(true)
  })
  it('is put away by one tap, which is said, and taken back by another', async () => {
    let undo = false
    await root([cameBack()], { ui: { toast: () => undo } } as never)
    await host.press(`away:${card}`)
    await host.tick(100)
    expect(host.toasts.at(-1)).toMatchObject({ text: 'Put away', action: 'Undo' })
    expect([there(card), host.storage.get('seen back')]).toEqual([false, [ID]])
    host.dispose()
    undo = true
    await root([cameBack()], { ui: { toast: () => undo } } as never)
    await host.press(`away:${card}`)
    await host.tick(100)
    expect([there(card), host.storage.get('seen back')]).toEqual([true, []])
  })
  it('is put away from its environment too', async () => {
    await open(
      'env',
      { id: 'cour-prod' },
      withHands(worker(counted()), () => [again()]),
    )
    await host.press('put-away')
    await host.tick(100)
    expect([read(host, 'trouble'), there('at-it')]).toEqual([['It is well'], false])
  })
  it('ends by itself after a day that was well, and not after one that wasn’t', async () => {
    const ago = (hours: number) => {
      const at = iso(NOW - hours * HOUR)
      return cameBack({ started_at: iso(NOW - (hours + 1) * HOUR) }, { came_back_at: at, until: at, since: at })
    }
    const old = () => {
      const w = mended()
      // What serves went live before it came back.
      for (const d of w.deployments['cour-prod']) if (d.number === 59) d.finished_at = iso(NOW - 600 * HOUR)
      w.days['cour-prod'] = w.days['cour-prod'].map((q) => ({ ...q, errors: 0 }))
      return w
    }
    for (const [hours, told] of [
      [23, true],
      [25, false],
      [20 * 24, false],
    ] as const) {
      await root([ago(hours)], {}, old())
      expect([hours, there(card)]).toEqual([hours, told])
      host.dispose()
    }
    const bad = old()
    bad.days['cour-prod'] = bad.days['cour-prod'].map((q, i) => (i > 40 && i < 46 ? { ...q, errors: q.requests } : q))
    await root([ago(25)], {}, bad)
    expect(there(card)).toBe(true)
    host.dispose()
    // Nor while nobody counts its requests: then nobody knows that it was well.
    const dark = old()
    dark.counted = NOW - 3 * HOUR
    await root([ago(25)], {}, dark)
    expect(there(card)).toBe(true)
  })
  it('has no way to give away what is another person’s, nor where the worker can’t', async () => {
    await root([cameBack({ own: false, started_by: 'Leo' })])
    expect([there(card), there(`hand:${card}`)]).toEqual([true, false])
  })
  it('is over once another version serves, or an agent has it again; not when one only explains it', async () => {
    const after = (more: Json) => watching({ id: 'hand-2', started_at: iso(at(0, 15, 10)), ...more })
    await root([cameBack(), after({ kind: 'ask', reach: 'look', verify: null, acts: [] })])
    expect(there(card)).toBe(true)
    host.dispose()
    await root([cameBack(), after({})])
    expect(there(card)).toBe(false)
    host.dispose()
    await root([cameBack()], {}, mended(true, at(0, 15, 9)))
    expect(there(card)).toBe(false)
  })
  it('is one card with what fails there now, that says so', async () => {
    const cloud = mended()
    cloud.projects[0].envs[0].looping = ['tracker']
    cloud.projects[0].envs[0].health = 'degraded'
    await root([cameBack()], {}, cloud)
    expect(there(card)).toBe(false)
    const said = read(host, 'failing:cour-prod')
    expect(said.join(' ')).toMatch(/It came back after what an agent did\./)
    expect(said).toContain('Give it to an agent again')
  })
})
