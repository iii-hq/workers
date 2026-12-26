/** What an agent is at, in words: from the worker's rows, with nothing guessed. */
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import {
  type Answered,
  actNote,
  actSays,
  answerText,
  type Free,
  factsOf,
  freeOf,
  freeOne,
  type Hand,
  headlineOf,
  inTurn,
  isItself,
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
  type Verify,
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
  DOUBTS,
  doubts,
  feed,
  hand,
  inProduction,
  LIVE,
  line,
  mended,
  queue,
  seen,
  twenty,
  verify,
  watching,
  wentLive,
} from './hands'
import { at, HOUR, iso, type Json, MINUTE, NOW, world } from './world'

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
  const SEEN = verify('not_seen', { seen: seen(120) })
  const LATE = verify('came_back', { came_back_at: iso(at(0, 16, 40)), seen: seen(120) })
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
    ['watching', { verify: at15 }, 'Not seen so far'],
    ['watching', { verify: { ...at15, seen: seen(12) } }, 'Not seen so far, 12 minutes'],
    [
      'watching',
      { verify: verify('verifying', { restart: { group: 'live', ready: false } }) },
      'It waits for the restart',
    ],
    ['back', { verify: verify('came_back') }, 'It came back. The agent looks again'],
    ['waiting', { state: 'waiting' }, 'It waits for something to finish'],
    ['quiet', { state: 'stalled' }, 'Nothing is heard from it'],
    ['not_seen', { state: 'done', result: 'not_seen', verify: SEEN }, 'Not seen again in 2 hours'],
    // It is still at it: writing what it found.
    ['not_seen', { verify: SEEN, changed: CHANGED }, 'Not seen again in 2 hours'],
    // Found after the agent was done, whatever it ended with; after it was stopped; and while its chat is still open.
    ['came_back', { state: 'done', result: 'not_seen', verify: LATE }, 'It came back'],
    ['came_back', { state: 'stopped', result: 'stopped', verify: LATE }, 'It came back'],
    ['came_back', { state: 'working', verify: LATE }, 'It came back'],
    ['came_back', { state: 'done', result: 'came_back', verify: verify('came_back') }, 'It came back'],
    ['not_known', { state: 'done', result: 'changed', verify: verify('not_known') }, 'Couldn’t look for it'],
    ['not_known', { state: 'done', verify: verify('not_known', { seen: seen(20) }) }, 'It can’t be told'],
    [
      'not_known',
      { state: 'done', verify: verify('not_known', { seen: seen(20), next_look_at: iso(at(0, 17)) }) },
      'It can’t be told yet',
    ],
    ['yours', { state: 'done', result: 'changed', changed: CHANGED }, 'Its fix is ready. You deploy it'],
    ['changed', { state: 'done', result: 'changed', acts: [act({})], changed: CHANGED }, 'It is done'],
    ['nothing', { state: 'done', result: 'changed_nothing' }, 'It changed nothing'],
    ['stopped', { state: 'stopped', result: 'stopped', acts: [act({})] }, 'It was stopped'],
  ]
  it.each(cases)('%s: %j', (stage, row, sentence) => {
    expect([stageOf(of(row)), sentenceOf(of(row), numbered)]).toEqual([stage, sentence])
  })
  it('says of each what it knows, and never that the problem is gone', () => {
    const over = (state: string, more: Json = {}) => proofOf(of({ state: 'done', verify: verify(state, more) }), NOW)
    expect([over('not_seen'), over('came_back', { note: 'It restarted 2 times.' }), over('came_back')]).toEqual([
      '',
      'It restarted 2 times.',
      'What came back wasn’t said.',
    ])
    expect([
      over('not_known', { note: 'Nothing ran there 6 minutes after the change: it was stopped.' }),
      over('not_known'),
    ]).toEqual([
      'Nothing ran there 6 minutes after the change: it was stopped.',
      'What would show it couldn’t be read.',
    ])
  })
  it('reads a state of a newer worker as at work, and an outcome as not known', () => {
    expect(stageOf(of({ state: 'dreaming' }))).toBe('looking')
    expect(of({ acts: [act({ outcome: 'perhaps' })] }).acts[0].outcome).toBe('unknown')
    expect(of({ verify: verify('perhaps') }).verify?.state).toBe('not_known')
    expect(readHand({ title: 'no id' })).toBeNull()
  })
})

describe('what was seen since', () => {
  const facts = (more: Json, state = 'not_seen', v: Json = {}, minutes = 118, now = LIVE + 121 * MINUTE) =>
    factsOf(of({ verify: verify(state, { seen: seen(minutes, more), ...v }) }).verify, now)
  const requests = (more: Json) => ({ requests: { ...(seen(118).requests as Json), ...more } })
  it('is its numbers, each only where it was read', () => {
    expect(facts({})).toBe(
      '540 requests since, 0 failed. Before the problem, 0 of 270 failed. The log was searched for its words.',
    )
    // iii cloud counts late: in the first minutes there is no number yet.
    expect(facts({}, 'not_seen', { next_look_at: iso(at(0, 17)) }, 8)).toBe(
      'The requests aren’t counted yet. Every line of the log was read.',
    )
    expect(facts({ ...requests({ counted: 812, failed: 3, before: null }) })).toBe(
      '812 requests since, 3 failed. The log was searched for its words.',
    )
    expect(facts({ ...requests({ counted: 1, failed: 1, before: { counted: 5, failed: 4 } }), log: null })).toBe(
      '1 request since, 1 failed. Before the problem, 4 of 5 failed.',
    )
    const [counted, failed] = [900, 1]
    expect(facts({ ...requests({ counted: 812, failed: 3, before: { counted, failed } }), log: null })).toBe(
      '812 requests since, 3 failed. Before the problem, 1 in 900 failed.',
    )
  })
  it('says nothing of a time before in which nobody came, or of which nothing is known', () => {
    for (const before of [{ counted: 0, failed: 0 }, null, undefined])
      expect(facts({ ...requests({ counted: 614, before }), log: null })).toBe('614 requests since, 0 failed.')
  })
  it('gives the requests a time of their own where they were counted long before the look', () => {
    // The second look came late: the problem is looked for all the same, and the counts stay as they were.
    const late = (more: Json = {}) => ({
      ...requests({ counted: 120, to: iso(LIVE + 28 * MINUTE), before: null, ...more }),
      log: null,
    })
    expect(facts(late())).toBe('120 requests in the first 28 minutes, 0 failed.')
    expect(facts(late({ counted: 0 }))).toBe('No request in the first 28 minutes.')
    expect(facts(late({ to: iso(LIVE + 60 * MINUTE) }))).toBe('120 requests in the first hour, 0 failed.')
    // The look ended 119 minutes and 6 seconds after it went live. A count is 10 minutes behind that, and no more.
    expect(facts(late({ to: iso(LIVE + 109 * MINUTE) }))).toBe('120 requests in the first 1 h 49 min, 0 failed.')
    expect(facts(late({ to: iso(LIVE + 109 * MINUTE + 6000) }))).toBe('120 requests since, 0 failed.')
    expect(facts(late({ to: null }))).toBe('120 requests since, 0 failed.')
  })
  it('doesn’t say again what came back, where that is that requests failed', () => {
    const back = (note: string) =>
      facts({ ...requests({ counted: 63, failed: 3 }), log: null }, 'came_back', { note }, 118)
    const [before, both] = ['Before the problem, 0 of 270 failed.', '63 requests since, 3 failed. ']
    expect(back('24 minutes after the change, 3 of 63 requests had failed.')).toBe(before)
    // Of others, these numbers are still to be said.
    for (const other of [
      'The log said the same once, 2 minutes after the change.',
      '24 minutes after the change, 13 of 63 requests had failed.',
      '7 minutes after the change, 3 of the last 63 requests had failed.',
    ])
      expect(back(other)).toBe(both + before)
  })
  it('says what a queue did of the time it was counted in, and of no more', () => {
    const [from, end] = [LIVE + 66_000, LIVE + 119 * MINUTE + 6000]
    const says = (first: number, more: Json = {}, now = end + MINUTE) =>
      facts({ requests: null, log: null, queue: queue(first, end, more) }, 'not_seen', {}, 118, now).replace(
        'The requests weren’t counted. orders::label: ',
        '',
      )
    // From the beginning, by the minute: all that was seen.
    expect([says(from + 40_000), says(from, { failed: 1, waiting: 1, out: 1240 })]).toEqual([
      '14 messages, none failed again.',
      '1,240 messages, 1 try failed, 1 waits.',
    ])
    // iii cloud keeps an hour of it: the rest of the two hours is not known.
    const hour = end - 58 * MINUTE
    expect([says(hour), says(hour, { out: 1, failed: 2, waiting: 3 })]).toEqual([
      '14 messages in the last hour, none failed again.',
      '1 message in the last hour, 2 tries failed, 3 wait.',
    ])
    // Read in the evening, the last hour is not the one before now.
    expect(says(hour, {}, end + 5 * HOUR)).toBe('14 messages in the last hour of that time, none failed again.')
    expect(says(end - 20 * MINUTE)).toBe('14 messages in the last 20 minutes, none failed again.')
    expect([says(hour, { out: 0 }), says(hour, { out: 0, waiting: 2 })]).toEqual([
      'no message in the last hour.',
      'no message in the last hour, 2 wait.',
    ])
  })
  it('leaves what still fails to be told once', () => {
    expect(facts({ log: null }, 'not_seen', { doubts: doubts('still_failing') })).toBe('540 requests since, 0 failed.')
  })
  it('says that nobody used it, and that nothing was counted, for what they are', () => {
    const none = requests({ counted: 0, failed: 0 })
    // What came by its queue wasn't read: only that no request came is known.
    expect(facts({ ...none, log: null })).toBe('No request since.')
    const end = LIVE + 119 * MINUTE
    const since = (more: Json, from = LIVE + 66_000) => facts({ ...none, queue: queue(from, end, more), log: null })
    expect(since({ out: 0 })).toBe('Nobody used it since.')
    expect(since({ out: 6 })).toBe('No request since. orders::label: 6 messages, none failed again.')
    expect(since({ out: 0, failed: 2 })).toBe('No request since. orders::label: 0 messages, 2 tries failed.')
    expect(since({ out: 0, waiting: 1 })).toBe('No request since. orders::label: no message, 1 waits.')
    // Of the hour before last nobody knows what the queue did.
    expect(since({ out: 0 }, end - HOUR)).toBe('No request since. orders::label: no message in the last hour.')
    expect(facts({ requests: null, log: null }, 'verifying')).toBe('The requests aren’t counted yet.')
    expect(facts({ requests: null, log: null }, 'not_seen', { next_look_at: iso(at(0, 18)) })).toMatch(/counted yet/)
    expect(facts({ requests: null, log: null })).toBe('The requests weren’t counted.')
  })
  it('is nothing where nothing was read, and a part that lacks a number is left out', () => {
    expect(factsOf(of({ verify: verify('not_known') }).verify, NOW)).toBe('')
    expect(factsOf(null, NOW)).toBe('')
    expect(of({ verify: verify('not_seen', { seen: { from: null, to: iso(NOW) } }) }).verify?.seen).toBeNull()
    const said = '540 requests since, 0 failed. Before the problem, 0 of 270 failed.'
    for (const part of ['from', 'to', 'out', 'failed', 'waiting'])
      expect(facts({ queue: queue(LIVE, NOW, { [part]: null }), log: {} })).toBe(said)
  })
  /** Each ordinary case and what is told of it at two looks, as the worker's own tests write them. */
  const told = readFileSync(new URL('../../tests/what_a_person_reads.txt', import.meta.url), 'utf8').split('\n')
  const looks = told.flatMap((row, i) => {
    if (!row.startsWith('  ')) return []
    const [about, ...weighs] = row
      .trim()
      .replace(/ \(next look: \d+\)$/, '')
      .split(/ (?=\[\w+\] )/)
    const m = about.match(
      /^(\w+)(?: ([\d.]+) to ([\d.]+))?(?:, (\d+) of (\d+) requests failed(?: \(before: (\d+) of (\d+)\))?)?(?:, (\d+) went through (\S+), (\d+) failed)?(, all of the log)?(?:\. (.+))?$/,
    )
    if (!m) throw new Error(`not read: ${row}`)
    const [, state, from, to, failed, counted, had, before, out, name, tries, whole, note] = m
    const when = (min: string) => LIVE + Number(min) * MINUTE
    const next = / \(next look: (\d+)\)$/.exec(row)?.[1]
    const v = verify(state.replace(/(?<=.)(?=[A-Z])/, '_').toLowerCase(), {
      note: note ?? null,
      doubts: weighs.map((w) => ({ kind: 'any', text: w.replace(/^\[\w+\] /, '') })),
      next_look_at: next ? iso(when(next)) : null,
      seen: from && {
        ...{ from: iso(when(from)), to: iso(when(to)), log: whole ? { whole: true } : null },
        requests: counted && {
          ...{ counted: Number(counted), failed: Number(failed), to: iso(when(to) - 6 * MINUTE) },
          before: before && { counted: Number(before), failed: Number(had) },
        },
        queue: name && queue(when(from), when(to), { name, out: Number(out), failed: Number(tries) }),
      },
    })
    const which = told.slice(0, i).findLast((t) => !t.startsWith(' '))
    return [{ row: `${which}: ${row.trim()}`, state, v, at: when(to ?? '1') }]
  })
  const READS: Record<string, RegExp> = {
    NotSeen: /^Not seen again in (\d+ (minutes|hours)|\d+ h \d+ min)$/,
    CameBack: /^It came back$/,
    NotKnown: /^(Couldn’t look for it|It can’t be told( yet)?)$/,
  }
  it.each(looks)('is told of $row', ({ state, v, at: now }) => {
    const h = of({ state: 'done', verify: v })
    expect(sentenceOf(h, numbered)).toMatch(READS[state])
    const said = [sentenceOf(h, numbered), proofOf(h, now), factsOf(h.verify, now)].join(' ')
    expect(said).not.toMatch(/\b(held|holds|fixed|solved|gone)\b|othing failed|\b0 of 0\b|undefined|NaN/i)
    // Why it isn't known, or what came back, is said; and what was read of the time that was seen, each thing once.
    const once =
      /requests had failed/.test(String(v.note)) && !(h.verify?.seen?.requests?.before || h.verify?.seen?.whole)
    expect([!!proofOf(h, now), !!factsOf(h.verify, now)]).toEqual([state !== 'NotSeen', !!h.verify?.seen && !once])
    expect(said).not.toMatch(/there again|Before the problem, \./)
    // A worker that wasn't ready is no sign of the problem itself: then no hour is said at which it was there again.
    if (state === 'CameBack') expect(isItself(h.verify as Verify)).toBe(!/ not ready |was down/.test(String(v.note)))
  })
  it('says the ordinary ones like this', () => {
    const says = (name: string, nth = 0) => {
      const { v, at: now } = looks.filter((l) => l.row.startsWith(`${name}:`))[nth]
      return [proofOf(of({ state: 'done', verify: v }), now), factsOf(of({ verify: v }).verify, now)].join('|')
    }
    expect([says('restarts'), says('restarts', 1), says('a queue', 1), says('a quiet app', 1)]).toEqual([
      '|The requests aren’t counted yet. Every line of the log was read.',
      '|540 requests since, 0 failed. Before the problem, 0 of 270 failed.',
      '|540 requests since, 0 failed. Before the problem, 0 of 270 failed. orders::label: 60 messages, none failed again.',
      '|No request since.',
    ])
    const alone = 'requests alone, '
    expect([
      says(`${alone}nobody came before that version, and nearly all of them still fail`),
      says(`${alone}and as many fail again`),
      says('it comes back in 40 minutes', 1),
      says('the same, and half of them still fail'),
    ]).toEqual([
      '24 minutes after the change, 60 of 60 requests had failed.|',
      '24 minutes after the change, 3 of 63 requests had failed.|Before the problem, 0 of 270 failed.',
      'The log said the same once, 40 minutes after the change.|181 requests since, 1 failed. Before the problem, 0 of 270 failed.',
      'Requests failed after the change, and iii cloud did not say whether it was for the same reason.|90 requests since, 45 failed. Every line of the log was read.',
    ])
    // The pictures say what the worker says; only whose it is differs.
    const all = told.join('\n')
    for (const text of Object.values(DOUBTS))
      expect(all).toContain(text.replace(/\bapi\b/, 'mail').replace(/\btracker\b/, 'orders'))
  })
  it('keeps what there is to weigh in its order, also of a kind that isn’t known here', () => {
    const v = of({
      verify: verify('not_seen', {
        doubts: [...doubts(...Object.keys(DOUBTS)), { kind: 'moon', text: 'It was a full moon.' }, { kind: 'rare' }],
      }),
    }).verify
    expect(v?.doubts.map((d) => d.text)).toEqual([...Object.values(DOUBTS), 'It was a full moon.'])
  })
  it('is looked for until its last look, however long after', () => {
    const v = (state: string, more: Json) => of({ verify: verify(state, more) }).verify as Verify
    expect(watchedTo(v('not_seen', { seen: seen(118) }), NOW)).toBe(LIVE + 66_000 + 118 * MINUTE)
    expect(watchedTo(v('verifying', { seen: seen(3) }), NOW)).toBe(at(0, 15, 20))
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
  it('count what isn’t known too', () => {
    const over = (state: string) => readHand(hand({ id: state, state: 'done', verify: verify(state) })) as Hand
    expect(headlineOf([over('not_seen'), over('not_known')]).detail).toBe(
      'Of 2 done, 1 not seen again and 1 not known.',
    )
  })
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
      detail: 'Of 16 done, 4 not seen again, 4 came back, 4 changed nothing and 4 stopped.',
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
