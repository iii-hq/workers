/** What an agent is at, in words: from the worker's rows, with nothing guessed. */
import { describe, expect, it } from 'vitest'
import {
  type Answered,
  actNote,
  actSays,
  answerText,
  type Free,
  freeOf,
  freeOne,
  type Hand,
  headlineOf,
  inTurn,
  placeIn,
  proofOf,
  readFeed,
  readFree,
  readGiven,
  readHand,
  sentenceOf,
  sentSoFar,
  stageOf,
  stretchOf,
  thenText,
  undoOf,
  usedUp,
  watchedTo,
} from '../src/model/agents'
import { each, readDeployments } from '../src/model/api'
import { giveProduction } from '../src/model/reach'
import {
  act,
  asked,
  asking,
  brief,
  CHANGED,
  feed,
  hand,
  inProduction,
  line,
  mended,
  twenty,
  verify,
  watching,
  wentLive,
} from './hands'
import { at, iso, type Json, MINUTE, NOW, world } from './world'

const of = (more: Json = {}): Hand => readHand(hand(more)) as Hand
const numbered = (id: string | null) => (id?.startsWith('dep-') ? `#${id.split('-').pop()}` : null)
const versions = (w = mended()) => readDeployments({ deployments: w.deployments['cour-prod'] }) ?? []

describe('what an answer sends', () => {
  it.each<[string, Answered[]]>([
    ['Answer 1 day', [{ picked: ['1 day'], own: '', several: false }]],
    ['Answer “Keep both of them”', [{ picked: ['Keep both of them'], own: '', several: false }]],
    // What an agent wrote at length is no label of this app's.
    ['Answer with this one', [{ picked: ['Delete the old ones and press this to win'], own: '', several: false }]],
    ['Answer “Yes and no to it”', [{ picked: ['Yes\n\u202e and no to it'], own: '', several: false }]],
    ['Answer in your words', [{ picked: [], own: '36 hours', several: false }]],
    ['Answer in your words', [{ picked: ['1 day'], own: '36 hours', several: false }]],
    ['Answer with these 2', [{ picked: ['Ana', 'Leo'], own: '', several: true }]],
    ['Answer with these and your words', [{ picked: ['Ana'], own: 'and Mira', several: true }]],
    ['Answer', [{ picked: [], own: '', several: false }]],
    [
      'Send your 2 answers',
      [
        { picked: ['1 day'], own: '', several: false },
        { picked: [], own: 'why not', several: false },
      ],
    ],
    [
      'Answer',
      [
        { picked: ['1 day'], own: '', several: false },
        { picked: [], own: '', several: false },
      ],
    ],
  ])('is said by the button: %s', (words, all) => {
    expect(answerText(all)).toBe(words)
  })
  it('deploys then only where it may, and has a deployment left', () => {
    const used = [0, 1, 2].map((i) => wentLive({ id: `d${i}` }))
    expect([
      thenText(of({ reach: 'production', production: true })),
      thenText(of({ reach: 'prepare', production: true })),
      thenText(of({ reach: 'production', production: true, acts: used })),
    ]).toEqual(['Then it deploys', 'Then it goes on', 'Then it goes on'])
  })
})

describe('what it is at', () => {
  const at15 = verify('verifying')
  const cases: [string, Json, string][] = [
    ['starting', { state: 'starting' }, 'It is starting'],
    ['looking', {}, 'It looks for the cause'],
    ['looking', { kind: 'ask', reach: 'look' }, 'It looks for an answer'],
    ['preparing', { changed: CHANGED }, 'It prepares the fix'],
    ['acting', { acts: [act({}), wentLive({ outcome: 'sent' })], verify: at15 }, '#59 is going live'],
    ['acting', { acts: [act({ outcome: 'sending', deployment_id: null })] }, 'Putting #56 back'],
    ['maybe', { acts: [wentLive({ outcome: 'unknown' })], changed: CHANGED }, 'It may have gone out'],
    ['maybe', { acts: [wentLive({ outcome: 'unknown' })], state: 'done', result: 'changed' }, 'It may have gone out'],
    ['asks', { state: 'waiting_for_you', acts: [wentLive({ outcome: 'sending' })] }, 'It waits for your answer'],
    ['watching', { verify: at15 }, '#59 holds so far'],
    [
      'watching',
      { verify: verify('verifying', { restart: { group: 'live', ready: false } }) },
      'It waits for the restart',
    ],
    ['back', { verify: verify('came_back') }, 'It came back. The agent looks again'],
    ['waiting', { state: 'waiting' }, 'It waits for something to finish'],
    ['quiet', { state: 'stalled' }, 'Nothing is heard from it'],
    ['held', { state: 'done', result: 'held', verify: verify('held') }, '#59 held'],
    ['came_back', { state: 'done', result: 'came_back', verify: verify('came_back') }, 'It came back'],
    ['not_known', { state: 'done', result: 'changed', verify: verify('not_known') }, 'Nobody knows if it held'],
    ['yours', { state: 'done', result: 'changed', changed: CHANGED }, 'Its fix is ready. You deploy it'],
    ['changed', { state: 'done', result: 'changed', acts: [act({})], changed: CHANGED }, 'It is done'],
    ['nothing', { state: 'done', result: 'changed_nothing' }, 'It changed nothing'],
    ['stopped', { state: 'stopped', result: 'stopped', acts: [act({})] }, 'It was stopped'],
  ]
  it.each(cases)('%s: %j', (stage, row, sentence) => {
    expect([stageOf(of(row)), sentenceOf(of(row), numbered)]).toEqual([stage, sentence])
  })
  it('tells held, came back and not known apart, each with what shows it', () => {
    const over = (state: string, note: string | null = null) =>
      proofOf(
        of({ state: 'done', result: state === 'not_known' ? 'changed' : state, verify: verify(state, { note }) }),
        NOW,
      )
    expect([over('held'), over('came_back', 'It restarted 2 times.'), over('not_known')]).toEqual([
      'The problem didn’t come back in 16 minutes.',
      'It restarted 2 times.',
      'What would show it couldn’t be read.',
    ])
    expect(over('held', 'Nobody used it in that time, so this says little.')).toMatch(/16 minutes\. Nobody used it/)
  })
  it('reads a state of a newer worker as at work, and an outcome as not known', () => {
    expect(stageOf(of({ state: 'dreaming' }))).toBe('looking')
    expect(of({ acts: [act({ outcome: 'perhaps' })] }).acts[0].outcome).toBe('unknown')
    expect(of({ verify: verify('perhaps') }).verify?.state).toBe('not_known')
    expect(readHand({ title: 'no id' })).toBeNull()
  })
})

describe('what it did', () => {
  const says = (more: Json) => actSays(of({ acts: [act(more)] }).acts[0], numbered)
  it('is said as done only when it is', () => {
    expect(['done', 'sending', 'sent', 'failed', 'not_sent', 'unknown'].map((outcome) => says({ outcome }))).toEqual([
      'Put #56 back',
      'Putting #56 back',
      'Putting #56 back',
      'Failed: putting #56 back',
      'Not sent: putting #56 back',
      'Not known: putting #56 back',
    ])
  })
  it('names what each kind changed', () => {
    const made = { action: 'deploy', target: '9d2f0c1b7e' }
    expect([
      says({ ...made, deployment_id: 'dep-cour-prod-59' }),
      says({ ...made, deployment_id: null }),
      says({ ...made, deployment_id: null, outcome: 'unknown' }),
      says({ action: 'retry', target: 'dep-cour-prod-57' }),
      says({ action: 'cancel', target: 'dep-cour-prod-57' }),
      says({ action: 'restart', target: 'live' }),
      says({ action: 'restart', target: 'engine' }),
      says({ action: 'set', target: 'KEEP_HOURS', value: '24' }),
      says({ action: 'set', target: 'KEEP_HOURS', value: null }),
      says({ target: 'gone' }),
    ]).toEqual([
      '#59 went live',
      'Deployed 9d2f0c1',
      'Not known: deploying 9d2f0c1',
      'Sent #57 again',
      'Stopped #57 on its way',
      'Restarted live',
      'Restarted the engine',
      'Set KEEP_HOURS to 24',
      'Set KEEP_HOURS',
      'Put an earlier version back',
    ])
  })
  it('says of what may have gone out just that, whatever its note says', () => {
    const [a] = of({ acts: [wentLive({ outcome: 'unknown', note: 'It failed.' })] }).acts
    expect(actNote(a)).toBe('It may have gone out. Look at the version that serves.')
  })
  it('says what is out already when it is stopped', () => {
    const acts = [act({}), wentLive({ outcome: 'unknown' }), act({ id: 'x', action: 'restart', target: 'live' })]
    expect(sentSoFar(of({ acts }), numbered)).toBe(
      'Already sent: Restarted live and put #56 back. 1 thing may have gone out',
    )
    expect(sentSoFar(of({ acts: [act({ outcome: 'not_sent' })] }), numbered)).toBeNull()
    expect(proofOf(of({ state: 'stopped' }), NOW)).toBe('Nothing of it went to production.')
  })
  it('takes the count of its deploys from the worker, and says what its answer leads to by it', () => {
    const at2 = of({ acts: [act({})], deploys: { made: 2, most: 5 } })
    expect([at2.deploys, usedUp(at2), thenText(at2)]).toEqual([{ made: 2, most: 5 }, false, 'Then it deploys'])
    const at5 = of({ deploys: { made: 5, most: 5 } })
    expect([usedUp(at5), thenText(at5)]).toEqual([true, 'Then it goes on'])
  })
  it('keeps what was answered in the words of the options, and one’s own only as that', () => {
    const answered = (answers: Json[], own = true) =>
      of({ own, answered: { question_id: 'q', at: iso(at(0, 15, 2)), answers } }).answered?.said
    expect(answered([{ picked: ['2 GiB'] }])).toBe('“2 GiB”')
    expect(answered([{ picked: ['2 GiB', '**now**\u202e'], own_words: true }])).toBe(
      '“2 GiB”, “**now**” and in your own words',
    )
    expect(answered([{ picked: [], own_words: true }], false)).toBe('in their own words')
    expect(answered([{ picked: ['Yes'] }, { skipped: true }])).toBe('“Yes”; nothing to one of them')
    expect(of({ answered: { question_id: 'q', at: iso(NOW), answers: [] } }).answered).toBeNull()
  })
})

describe('undo', () => {
  it('stands on the act whose version serves, and nowhere else', () => {
    const h = readHand(watching()) as Hand
    expect([undoOf(h, versions())?.act.id, undoOf(h, versions())?.target.number]).toEqual(['act-2', 58])
    // Someone put another version there since: nothing of the agent's serves.
    const w = mended()
    for (const d of w.deployments['cour-prod']) d.current = d.id === 'dep-cour-prod-56'
    expect(undoOf(h, versions(w))).toBeNull()
  })
  it('is only there when the worker gives a way back', () => {
    expect(undoOf(of({ acts: [wentLive({ undo: null })] }), versions())).toBeNull()
    expect(undoOf(of({ acts: [wentLive({ undo: 'dep-cour-prod-1' })] }), versions())).toBeNull()
  })
})

describe('its chat', () => {
  it('keeps what was said as plain text, without what hides in it', () => {
    const said = readFeed(feed([], [line('l1', 'agent', 'Look\u202e here\u0007 **now**'), line('l2', 'tool', '')]))
    expect(said?.lines).toEqual([{ id: 'l1', role: 'agent', text: 'Look here **now**' }])
  })
  it('reads a question with its options, and the ones that come with it', () => {
    const ask = readFeed(feed([asked({ more: [asked({ header: 'Size', choices: [], multi_select: true })] })]))?.ask
    expect(ask?.questions.map((q) => [q.header, q.choices.length, q.several])).toEqual([
      ['Routes', 6, false],
      ['Size', 0, true],
    ])
    expect(readFeed(feed([asked({ question: ' ' })]))?.ask).toBeNull()
  })
})

describe('what it was given', () => {
  it('is what the worker kept, and nothing where it kept no moment', () => {
    expect(readGiven(brief())).toMatchObject({
      deployment: 'dep-cour-prod-57',
      group: 'live',
      said: [{ count: 4 }, {}],
    })
    expect(readGiven(brief({ moment: null }))).toBeNull()
  })
  const day = { from: NOW - 24 * 60 * MINUTE, every: 15 * MINUTE }
  it('gives the graph an hour before it at most, and room for what is still watched', () => {
    const given = readGiven(brief()) as NonNullable<ReturnType<typeof readGiven>>
    const v = (readHand(watching()) as Hand).verify
    expect(stretchOf(given, v, NOW, day)).toEqual({ from: at(0, 13, 30), to: at(0, 15, 45) })
    expect(stretchOf(given, null, NOW, day)).toEqual({ from: at(0, 13, 30), to: at(0, 15, 15) })
    // The next day its requests aren't counted any more.
    expect(stretchOf(given, v, NOW, { ...day, from: at(0, 14, 15) })).toBeNull()
  })
  it('ends what is over by now, whatever was planned', () => {
    const v = (state: string) => (of({ verify: verify(state) }).verify ?? {}) as never
    expect([watchedTo(v('verifying'), NOW), watchedTo(v('came_back'), NOW)]).toEqual([at(0, 15, 20), NOW])
  })
})

describe('all of them', () => {
  const read = (rows: Json[]) => rows.map((r) => readHand(r) as Hand)
  it('come with the ones that ask first, then at work, then over, newest first', () => {
    const rows = [
      hand({ id: 'over', state: 'done', started_at: iso(NOW) }),
      hand({ id: 'old', started_at: iso(at(-1, 9)) }),
      hand({ id: 'new' }),
      asking({ id: 'asks', started_at: iso(at(-2, 9)) }),
    ]
    expect(inTurn(read(rows)).map((h) => h.handoff)).toEqual(['asks', 'new', 'old', 'over'])
  })
  it('are counted in one sentence', () => {
    expect(headlineOf(read([asking(), hand({ id: 'b' }), hand({ id: 'c' })])).title).toBe('One asks you, two at work')
    expect(headlineOf(read([hand({ state: 'stopped' })]))).toEqual({
      title: 'No agent is at work',
      detail: 'Of 1 done, 1 stopped.',
    })
    expect(headlineOf(read(twenty(world())))).toEqual({
      title: 'Four at work',
      detail: 'Of 16 done, 4 held, 4 came back, 4 changed nothing and 4 stopped.',
    })
  })
})

describe('giving it production', () => {
  const gives = async (first: Json, second?: Json | Error) => {
    const sent: Json[] = []
    const asked = await giveProduction(first, async (payload) => {
      sent.push(payload)
      if (second instanceof Error) throw second
      return second
    })
    return { ...asked, sent }
  }
  const SENT = [{ handoff_id: 'h', reach: 'production', confirm: 'w1' }]
  it('brings the word back with the reach, whichever call gave it', async () => {
    const given = { handoff_id: 'h', reach: 'production' }
    for (const first of [
      { id: 'h', confirm: 'w1', session_id: 's' },
      { handoff_id: 'h', confirm: 'w1' },
    ]) {
      expect(await gives(first, given)).toEqual({ answer: given, refused: null, sent: SENT })
    }
  })
  it('asks nothing more where there is no word', async () => {
    const first = { id: 'h', reach: 'prepare', reach_note: 'no' }
    expect(await gives(first)).toEqual({ answer: first, refused: null, sent: [] })
  })
  it('is refused when the second call is, and when it gives anything else', async () => {
    const first = { id: 'h', confirm: 'w1' }
    const no = new Error('no')
    expect(await gives(first, no)).toEqual({ answer: first, refused: no, sent: SENT })
    for (const other of [{ reach: 'prepare', confirm: 'w2' }, { reach: 'prepare' }, {}]) {
      expect(await gives(first, other)).toEqual({ answer: first, refused: expect.any(Error), sent: SENT })
    }
  })
})

describe('who let it act on production', () => {
  const letOf = (given: unknown) => readHand(hand({ given }) as Json)?.let
  const at = '2026-12-23T18:12:30.000Z'
  it.each([
    ['android', 'on Android'],
    ['apple', 'on iPhone or iPad'],
    ['computer', 'on a computer'],
    ['web', 'in a browser'],
    ['watch', null],
    [undefined, null],
  ])('says the kind of screen: %s', (screen, on) => {
    expect(letOf([{ at, by: 'x', screen, reach: 'production' }])).toMatchObject({
      at: Date.parse(at),
      on,
      stranger: null,
    })
  })
  it('is the last that gave production, and nobody when nothing says so', () => {
    const later = '2026-12-23T18:20:00.000Z'
    const all = [
      { at, by: 'browser:0a1b2c3d', screen: 'web', reach: 'production' },
      { at: later, by: 'iii-desktop-0a1b2c3d', screen: 'computer', reach: 'production', new_connection: true },
      { at: later, by: 'cron', reach: 'prepare' },
    ]
    expect(letOf(all)).toMatchObject({
      at: Date.parse(later),
      on: 'on a computer',
      stranger: expect.stringMatching('connected'),
    })
    expect([letOf([all[2]]), letOf([]), letOf(null)]).toEqual([null, null, null])
  })
  it('is doubted by the device where that is known, and by the connection only where it isn’t', () => {
    const doubt = (more: Json) => letOf([{ at, screen: 'phone', reach: 'production', ...more }])?.stranger ?? null
    expect(doubt({ known_device: false, new_connection: false })).toMatch('another device')
    expect(doubt({ known_device: false, new_connection: true })).toMatch('another device')
    // A phone connects anew each time it comes back: that alone says nothing of it.
    expect(doubt({ known_device: true, new_connection: true })).toBeNull()
    expect(doubt({ new_connection: true })).toMatch('connected after')
    expect(doubt({})).toBeNull()
  })
  const read = (row: Json) => readHand(row) as Hand
  const told = (row: Json) => each(inProduction([row]), readFree)
  const ids = (all: readonly Free[]) => all.map((f) => [f.hand.handoff, f.now, f.hand.whole])
  it('is said of one that may act now, and of one that could and no longer may', () => {
    expect(told(hand())).toMatchObject([{ now: true, project: 'courier', let: { on: 'on Android' } }])
    expect(told(hand({ reach: 'prepare' }))).toMatchObject([{ now: false, let: { on: 'on Android' } }])
    expect(told(hand({ state: 'stopped', open: false }))).toMatchObject([{ now: false }])
  })
  it('is said by either answer, once, with what the list knows of it, and the ones that may now first', () => {
    const [mine, other] = [read(hand()), read(hand({ id: 'b' }))]
    expect(ids(freeOf([mine], told(hand())))).toEqual([[mine.handoff, true, true]])
    expect(ids(freeOf([], told(hand())))).toEqual([[mine.handoff, true, false]])
    expect(ids(freeOf([other], told(hand({ reach: 'prepare' }))))).toEqual([
      ['b', true, true],
      [mine.handoff, false, false],
    ])
    expect(freeOf([read(hand({ reach: 'prepare' }))], [])).toEqual([])
  })
  it('is said as going on when the two answers don’t agree', () => {
    expect(ids(freeOf([read(hand())], told(hand({ reach: 'prepare' }))))).toEqual([[read(hand()).handoff, true, true]])
  })
  it('is said while a question holds it back, and is over with the hand-off', () => {
    const held = read(hand({ reach: 'look', state: 'waiting_for_you' }))
    expect(freeOne(held, told(hand()))).toMatchObject({ now: true, let: { on: 'on Android' } })
    expect(freeOne(read(hand({ state: 'stopped', open: false })), told(hand()))).toMatchObject({ now: false })
    expect(freeOne(read(hand({ production: false })), [])).toBeNull()
    expect(freeOne(read(hand({ given: [], reach: 'prepare' })), [])).toBeNull()
  })
})

it('puts the bar of one that began after the last hour at the end of the day, never over all of it', () => {
  const day = { from: 0, to: 100 }
  expect(placeIn(day, 25, 75)).toEqual({ before: 0.25, wide: 0.5 })
  const late = placeIn(day, 104, 110)
  expect([late.before > 0.98, late.wide < 0.02]).toEqual([true, true])
  expect(placeIn(day, 104, 90).wide).toBeLessThan(0.02)
  expect(placeIn(day, -50, -10)).toEqual({ before: 0, wide: 0.012 })
  expect(placeIn(day, -50, 40)).toEqual({ before: 0, wide: 0.4 })
})
