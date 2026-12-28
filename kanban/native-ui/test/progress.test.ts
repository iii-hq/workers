/**
 * How far a ticket is: the ring, what done means with its proofs, the plan, where it stands in its milestones, and the
 * two answers a finished one waits for.
 */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import {
  callsOf,
  cards,
  type FakeKanban,
  HOUR,
  onTop,
  type Payload,
  sentenceOf,
  start,
  talkOf,
  ticketList,
  topCard,
  unanswered,
} from './fake'
import { NOW, programme } from './world'

const WIDE = { windowClass: 'wide', width: 1440, platform: 'macos' } as const
const at = (hours: number) => new Date(NOW - hours * HOUR).toISOString()

/** KAN-62 whole: four things done means, two of them met, and a plan at its fourth step. */
function whole(change?: (t: Payload, f: FakeKanban) => void): FakeKanban {
  const f = programme()
  const t = f.get('KAN-62') as Payload
  t.criteria = [
    {
      id: 'c1',
      text: 'No delivery is lost while a key changes',
      met: true,
      proof: { text: '4 tests', link: 'https://example.com/tests' },
      by: 'backend-engineer',
      at: at(2),
    },
    { id: 'c2', text: 'The old key stops after its time', met: true, proof: null, by: 'user', at: at(1) },
    { id: 'c3', text: 'The page says which key is used', met: false },
    { id: 'c4', text: 'It is in the docs', met: false },
  ]
  t.plan = {
    steps: [
      { id: 's1', title: 'Read the current rotation', state: 'done', at: at(3) },
      { id: 's2', title: 'Two keys at once', state: 'done', at: at(2) },
      { id: 's3', title: 'Sign with both', state: 'done', at: null },
      { id: 's4', title: 'Overlap of two keys', state: 'doing', at: at(0.5) },
      { id: 's5', title: 'Say it in the docs', state: 'todo' },
      { id: 's6', title: 'QA Engineer checks it', state: 'todo' },
    ],
    doing: 'Writing the overlap test',
    by: 'backend-engineer',
    at: at(0.1),
  }
  change?.(t, f)
  return f
}

const openTicket = async (key = 'KAN-62', fake = whole(), env: Payload = {}, options: Payload = {}) => {
  const started = await start({ fake, now: NOW, env, storage: { filters: { projects: ['webhooks'] } }, ...options })
  const { host } = started
  const id = fake.get(key)?.id as string
  const lane = `lane:${fake.get(key)?.status}`
  await host.itemPress(lane, id)
  await host.settle()
  return started
}
const kindOf = (host: TestHost, is: string) => ticketList(host).filter((i) => i[is])
const texts = (host: TestHost, tag: string) =>
  host.findAll({ type: 'Text' }, { within: host.find(tag).id }).map((n) => n.props?.text)
const tick = (host: TestHost, id: string, on: boolean) =>
  host.itemEmit('conversation', `@c${id}`, { type: 'Checkbox' }, 'change', [on])

describe('how far it is', () => {
  it('on a phone: the ring, what done means with its proofs, then the milestones it is in', async () => {
    const { host } = await openTicket()
    const [ring] = kindOf(host, 'isRing')
    expect(ring).toMatchObject({
      text: '2',
      unit: '/4',
      inside: '2 of 4 met',
      outside: 'Step 4 of 6',
      count: '2 of 4 met, Step 4 of 6',
    })
    // The plan goes around it: what is done together, the step it is on, the rest.
    expect(ring.arcs.map((a: Payload) => [a.label, a.total])).toHaveLength(6)
    const points = kindOf(host, 'isPoint')
    expect(points.map((p) => [p.criterion, p.checked, p.proof])).toEqual([
      ['No delivery is lost while a key changes', true, '4 tests'],
      ['The old key stops after its time', true, ''],
      ['The page says which key is used', false, ''],
      ['It is in the docs', false, ''],
    ])
    // Its two milestones, each with the ticket's own block marked.
    const placed = kindOf(host, 'isMilestone')
    expect(placed.map((m) => [m.n, m.heading])).toEqual([
      [2, 'Signed payloads'],
      [3, 'Security audit'],
    ])
    for (const m of placed) expect(m.own).toBe('ticket-62')
    expect(sentenceOf(host, 'state')).toContain('Signed payloads and Security audit')
  })

  it('on a wide screen the side has the ring, the steps with their times and the milestones, once', async () => {
    const { host } = await openTicket('KAN-62', whole(), WIDE)
    const steps = host.prop('plan', 'items') as unknown as Payload[]
    expect(steps.map((s) => s.state)).toEqual(['done', 'done', 'done', 'active', 'pending', 'pending'])
    // Which step it is on says what the agent is at, where that says more.
    expect(steps[3]).toMatchObject({ title: 'Overlap of two keys', detail: 'Writing the overlap test' })
    expect(steps[0].end).toMatch(/^\d\d:\d\d$/)
    expect(steps[2].end).toBe('')
    expect(texts(host, 'about')).toEqual(expect.arrayContaining(['Plan', 'Signed payloads', 'Security audit']))
    expect(kindOf(host, 'isRing')).toHaveLength(0)
    expect(kindOf(host, 'isMilestone')).toHaveLength(0)
    expect(kindOf(host, 'isPoint')).toHaveLength(4)
  })

  it('while it asks something, its step waits for the person', async () => {
    const fake = whole((t, f) => {
      f.ask(t.key, { header: 'Page', question: 'Which page?', options: [{ label: 'A' }, { label: 'B' }] } as never)
    })
    const { host } = await openTicket('KAN-62', fake, WIDE)
    expect((host.prop('plan', 'items') as unknown as Payload[])[3].state).toBe('blocked')
  })

  it('nothing to say is nothing drawn, and a ticket with hundreds of points and steps still opens', async () => {
    const { host } = await openTicket('KAN-67', programme())
    for (const is of ['isRing', 'isPoint']) expect(kindOf(host, is)).toHaveLength(0)
    const many = whole((t) => {
      t.criteria = Array.from({ length: 300 }, (_, i) => ({ id: `c${i}`, text: `Point ${i}`, met: i % 2 === 0 }))
      t.plan.steps = Array.from({ length: 200 }, (_, i) => ({ id: `s${i}`, title: `Step ${i}`, state: 'todo' }))
    })
    const big = await openTicket('KAN-62', many, WIDE)
    expect(big.host.failed).toBeNull()
    expect(kindOf(big.host, 'isPoint')).toHaveLength(300)
  })
})

describe('what done means', () => {
  it('the person says one is met, for the person: no proof is asked', async () => {
    const { host } = await openTicket()
    await tick(host, 'c3', true)
    await host.settle()
    expect(callsOf(host, 'ticket::criterion')).toEqual([{ id: 'ticket-62', criterion: 'c3', met: true, actor: 'user' }])
    expect(kindOf(host, 'isPoint')[2]).toMatchObject({ checked: true, proof: '' })
    expect(kindOf(host, 'isRing')[0]).toMatchObject({ text: '3' })
    // The conversation says it, in words.
    expect(talkOf(host).at(-1)?.text).toContain('You met “The page says which key is used”')
  })

  it('taking back one that has a proof asks first; one the person said does not', async () => {
    const { host, answers } = await openTicket()
    answers.confirms.push(false, true)
    await tick(host, 'c1', false)
    await host.settle()
    expect(callsOf(host, 'ticket::criterion')).toHaveLength(0)
    expect(kindOf(host, 'isPoint')[0]).toMatchObject({ checked: true, proof: '4 tests' })
    await tick(host, 'c1', false)
    await host.settle()
    expect(kindOf(host, 'isPoint')[0]).toMatchObject({ checked: false, proof: '' })
    await tick(host, 'c2', false)
    await host.settle()
    expect(callsOf(host, 'ticket::criterion').map((c) => [c.criterion, c.met])).toEqual([
      ['c1', false],
      ['c2', false],
    ])
  })

  it('refused, it is as it was and says why', async () => {
    const { host, fake } = await openTicket()
    fake.overrides['ticket::criterion'] = () => {
      throw new Error('KAN-62 has no such criterion: c3')
    }
    await tick(host, 'c3', true)
    await host.settle()
    expect(kindOf(host, 'isPoint')[2]).toMatchObject({ checked: false })
    expect(host.toasts.at(-1)).toMatchObject({ kind: 'error' })
  })

  it('is written one to a line: a line left as it was keeps its proof, an empty or a second one is no line', async () => {
    const { host } = await openTicket()
    await host.itemEmit('conversation', kindOf(host, 'canEdit')[0].key, 'edit-means', 'press', [])
    await host.settle()
    expect(topCard(host)?.name).toBe('text')
    const field = onTop(host, { type: 'TextField' })
    expect(host.prop(field, 'value')).toBe(
      'No delivery is lost while a key changes\nThe old key stops after its time\nThe page says which key is used\nIt is in the docs',
    )
    await host.type(field, 'No delivery is lost while a key changes\n\n  It is in the docs \nIt is in the docs\nNew')
    await host.press(onTop(host, { type: 'Button', kind: 'primary' }))
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)?.criteria).toEqual([
      'No delivery is lost while a key changes',
      'It is in the docs',
      'New',
    ])
    expect(kindOf(host, 'isPoint').map((p) => p.proof)).toEqual(['4 tests', '', ''])
  })

  it('what an agent added while the person wrote stays, with its proof', async () => {
    const { host, fake } = await openTicket()
    await host.itemEmit('conversation', kindOf(host, 'canEdit')[0].key, 'edit-means', 'press', [])
    await host.settle()
    const said = (fake.get('KAN-62') as Payload).criteria.map((c: Payload) => c.text)
    fake.answer('kanban::ticket::update', {
      id: 'KAN-62',
      criteria: [...said, 'Both keys are in the log'],
      actor: 'backend-engineer',
    })
    const added = (fake.get('KAN-62') as Payload).criteria.at(-1)
    Object.assign(added, { met: true, proof: { text: '2 tests' } })
    await host.type(onTop(host, { type: 'TextField' }), `${said.slice(0, 3).join('\n')}\nMine`)
    await host.press(onTop(host, { type: 'Button', kind: 'primary' }))
    await host.settle()
    expect(host.requests.filter((r) => r.method === 'confirm')).toHaveLength(0)
    expect(callsOf(host, 'ticket::update').at(-1)?.criteria).toEqual([
      ...said.slice(0, 3),
      'Mine',
      'Both keys are in the log',
    ])
    expect(kindOf(host, 'isPoint').map((p) => p.proof)).toEqual(['4 tests', '', '', '', '2 tests'])
  })

  /** What done means is opened to be written, `words` are put there and saved; answers with what was there. */
  const writes = async (host: TestHost, words?: string) => {
    if (topCard(host)?.name !== 'text') {
      await host.itemEmit('conversation', kindOf(host, 'canEdit')[0].key, 'edit-means', 'press', [])
      await host.settle()
    }
    const field = onTop(host, { type: 'TextField' })
    const had = host.prop(field, 'value')
    if (words !== undefined) await host.type(field, words)
    await host.press(onTop(host, { type: 'Button', kind: 'primary' }))
    await host.settle()
    return had
  }

  it('one with a proof that is taken out, or put in other words, asks first', async () => {
    const { host, answers } = await openTicket()
    const rest = 'The old key stops after its time\nThe page says which key is used\nIt is in the docs'
    const other = `No delivery is lost, ever\n${rest}`
    answers.confirms.push(false)
    await writes(host, other)
    expect(host.requests.filter((r) => r.method === 'confirm').at(-1)?.args).toMatchObject({
      title: 'Take it back?',
      message: "No delivery is lost while a key changes. It isn't met any more, and its proof goes: 4 tests.",
    })
    expect(callsOf(host, 'ticket::update')).toEqual([])
    // Not that: what was written is still there.
    answers.confirms.push(true)
    expect(await writes(host)).toBe(other)
    expect(callsOf(host, 'ticket::update').at(-1)?.criteria).toEqual(other.split('\n'))
    // One the person said was met has no proof to lose.
    await writes(host, 'It is in the docs')
    expect(host.requests.filter((r) => r.method === 'confirm')).toHaveLength(2)
    expect(kindOf(host, 'isPoint')).toHaveLength(1)
  })

  it('isn’t saved over what can’t be read: the words are there on the next try', async () => {
    const { host, fake } = await openTicket()
    const said = (fake.get('KAN-62') as Payload).criteria.map((c: Payload) => c.text).join('\n')
    fake.overrides['ticket::get'] = () => {
      throw unanswered()
    }
    await writes(host, `${said}\nMine`)
    expect(callsOf(host, 'ticket::update')).toEqual([])
    expect(topCard(host)?.name).toBe('ticket')
    expect(host.toasts.at(-1)).toMatchObject({ kind: 'error', text: expect.stringContaining('Your words are kept') })
    delete fake.overrides['ticket::get']
    // Somebody added one meanwhile: it stays, as it would have then.
    fake.answer('kanban::ticket::update', {
      id: 'KAN-62',
      criteria: [...said.split('\n'), 'Theirs'],
      actor: 'tech-lead',
    })
    expect(await writes(host)).toBe(`${said}\nMine`)
    const saved = callsOf(host, 'ticket::update').at(-1)?.criteria as string[]
    expect([...saved].sort()).toEqual([...said.split('\n'), 'Mine', 'Theirs'].sort())
    expect(await writes(host)).toBe(saved.join('\n'))
  })

  it('what an agent does while it is open is seen: a point met, a step done', async () => {
    const { host, fake } = await openTicket()
    await fake.elsewhere('ticket::criterion', {
      id: 'KAN-62',
      criterion: 'c4',
      met: true,
      proof: { text: 'docs.md' },
      actor: 'backend-engineer',
    })
    await host.tick(1000)
    expect(kindOf(host, 'isPoint')[3]).toMatchObject({ checked: true, proof: 'docs.md' })
    const t = fake.get('KAN-62') as Payload
    t.plan.steps[3].state = 'done'
    t.updated_at = fake.stamp()
    await fake.emit('ticket.progress', t as never)
    await host.tick(1000)
    expect(kindOf(host, 'isRing')[0].outside).toBe('Step 5 of 6')
  })
})

describe('the conversation', () => {
  it('says in words what became of its milestones, of what done means and of its date', async () => {
    const fake = whole((t) => {
      const change = (field: string, from: string | null, to: string | null) => ({
        id: `x-${field}-${from}-${to}`,
        ticket_id: t.id,
        seq: t.activity.length + 1,
        type: 'ticket.updated',
        actor: 'backend-engineer',
        at: at(1),
        changes: [{ field, from, to }],
      })
      for (const [field, from, to] of [
        ['milestone', null, 'Dashboard GA'],
        ['criterion', 'It is in the docs', null],
        ['criterion_dropped', `${'x'.repeat(200)} (it was met)`, null],
        ['criterion_dropped', 'Refuses a wrong signature (it was not met)', null],
        ['due_at', null, '2026-12-20'],
        ['due_at', '2026-12-20', null],
      ] as const)
        t.activity.push(change(field, from, to))
    })
    const { host } = await openTicket('KAN-62', fake)
    const run = kindOf(host, 'isRun')[0]
    await host.itemEmit('conversation', run.key, 'changes', 'press', [])
    await host.settle()
    const said = kindOf(host, 'isChange').map((i) => i.text)
    expect(said).toEqual(
      expect.arrayContaining([
        expect.stringContaining('Dashboard GA'),
        'Backend Engineer took back “It is in the docs”',
        `Backend Engineer dropped “${'x'.repeat(79)}…”, which was met`,
        'Backend Engineer dropped “Refuses a wrong signature”, which was not met',
        'Backend Engineer made it due Dec 20',
        'Backend Engineer took the due date off',
      ]),
    )
  })
})

describe('when it is due', () => {
  it('is picked, said in its sentence, and taken away', async () => {
    const { host, answers } = await openTicket()
    answers.menus.push('Due date…')
    await host.press('ticket-menu')
    await host.settle()
    expect(topCard(host)?.name).toBe('day')
    await host.press(onTop(host, 'save-day'))
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)).toMatchObject({ due_at: '2026-12-29' })
    expect(sentenceOf(host, 'state')).toContain('Dec 29')
    answers.menus.push('Due date…')
    await host.press('ticket-menu')
    await host.settle()
    await host.press(onTop(host, 'no-day'))
    await host.settle()
    expect(callsOf(host, 'ticket::update').at(-1)).toMatchObject({ due_at: null })
    expect(sentenceOf(host, 'state')).not.toContain('Dec 29')
  })
})

describe('ready for you', () => {
  it('approved, it is done; the card on the board says the same', async () => {
    const { host } = await openTicket('KAN-61', programme(), WIDE)
    expect(texts(host, 'ready')).toContain('Ready for you. All 6 points are met.')
    await host.press(onTop(host, 'approve'))
    await host.settle()
    expect(callsOf(host, 'ticket::move').at(-1)).toMatchObject({ id: 'ticket-61', status: 'done' })
    expect(host.findAll('ready')).toHaveLength(0)
  })

  it('sent back, what is missing is said first, and it goes to whoever works', async () => {
    const { host } = await openTicket('KAN-61', programme())
    await host.press(onTop(host, 'send-back'))
    await host.settle()
    await host.type(onTop(host, { type: 'TextField' }), 'Not on a phone.')
    await host.press(onTop(host, { type: 'Button', kind: 'primary' }))
    await host.settle()
    expect(callsOf(host, 'comment::create').at(-1)).toMatchObject({ body: 'Not on a phone.' })
    expect(callsOf(host, 'ticket::move').at(-1)).toMatchObject({ status: 'in_progress' })
    expect(host.toasts.at(-1)?.text).toBe('KAN-61 went back')
  })

  it('says how many points there are now, and goes when one is not met any more', async () => {
    const { host, fake } = await openTicket('KAN-61', programme(), WIDE)
    const t = fake.get('KAN-61') as Payload
    const now = async (met: number, total: number) => {
      t.criteria = { met, total }
      await fake.elsewhere('comment::create', { ticket_id: t.id, body: 'One point more.', author: 'qa-engineer' })
      await host.tick(1_500)
    }
    await now(7, 7)
    expect(texts(host, 'ready')).toContain('Ready for you. All 7 points are met.')
    fake.hold('overview::get')
    await now(6, 7)
    expect(host.findAll('ready')).toHaveLength(0)
  })

  it('sent back twice while the words are on their way, they are said once', async () => {
    const { host, fake } = await openTicket('KAN-61', programme())
    fake.hold('comment::create')
    await host.press(onTop(host, 'send-back'))
    await host.settle()
    await host.type(onTop(host, { type: 'TextField' }), 'Not on a phone.')
    await host.press(onTop(host, { type: 'Button', kind: 'primary' }))
    await host.settle()
    await host.tick(1_000)
    await host.press(onTop(host, 'send-back'))
    await host.settle()
    expect(host.toasts.at(-1)?.text).toBe('KAN-61 is already going back')
    expect(topCard(host)?.name).toBe('ticket')
    fake.release('comment::create')
    await host.settle()
    expect(callsOf(host, 'comment::create')).toHaveLength(1)
    expect(host.toasts.at(-1)?.text).toBe('KAN-61 went back')
  })

  it('closed without a word, nothing happens', async () => {
    const { host } = await openTicket('KAN-61', programme())
    await host.press(onTop(host, 'send-back'))
    await host.settle()
    await host.back()
    expect(callsOf(host, 'ticket::move')).toHaveLength(0)
  })

  it.each<[string, (t: Payload) => void, string]>([
    ['an agent took it again', (t) => Object.assign(t, { status: 'in_progress' }), 'KAN-61 is in In progress now'],
    ['it was deleted', (t) => Object.assign(t, { deleted_at: at(0) }), 'KAN-61 was deleted'],
    [
      'something it had to be is not met any more',
      (t) => Object.assign(t, { criteria: { met: 5, total: 6 } }),
      "KAN-61 isn't ready any more, 5 of 6 is met now",
    ],
    [
      'somebody went to work on it',
      (t) => Object.assign(t, { at_work: 'backend-engineer' }),
      "KAN-61 isn't ready any more, Backend Engineer is working on it",
    ],
  ])('approved after %s, nothing changes and it says what did', async (_, change, why) => {
    const { host, fake } = await openTicket('KAN-61', programme(), WIDE)
    // No event said it here.
    const t = fake.get('KAN-61') as Payload
    change(t)
    const { overview } = fake
    if (t.at_work)
      fake.overview = (p) => {
        const o = overview?.(p) as Payload
        return { ...o, working: [{ ...o.working[0], who: t.at_work, ticket: { ...o.working[0].ticket, id: t.id } }] }
      }
    await host.press(onTop(host, 'approve'))
    await host.settle()
    expect(callsOf(host, 'ticket::move')).toEqual([])
    expect(host.toasts.at(-1)?.text).toBe(`Nothing changed: ${why}`)
  })

  /** Sends KAN-61 back with `words`, or with what is in the field. */
  const sends = async (host: TestHost, words?: string) => {
    await host.press(onTop(host, 'send-back'))
    await host.settle()
    const field = onTop(host, { type: 'TextField' })
    const had = host.prop(field, 'value')
    if (words !== undefined) await host.type(field, words)
    await host.press(onTop(host, { type: 'Button', kind: 'primary' }))
    await host.settle()
    return had
  }

  it('sent back with no answer from the engine: the words that arrived are not said twice', async () => {
    const { host, fake } = await openTicket('KAN-61', programme(), WIDE)
    let sent: Payload = {}
    fake.overrides['comment::create'] = (p) => {
      delete fake.overrides['comment::create']
      sent = p
      throw unanswered()
    }
    await sends(host, 'Not on a phone.')
    expect(host.toasts.at(-1)?.text).toBe(
      "It isn't known whether your words arrived. KAN-61 stays where it is, and your words are kept for the next try",
    )
    expect(fake.get('KAN-61')?.status).toBe('in_review')
    // It lands after all, and no event says so.
    fake.later(() => fake.answer('kanban::comment::create', sent as never))
    expect(await sends(host)).toBe('Not on a phone.')
    expect(fake.get('KAN-61')?.comments.filter((c: Payload) => c.body === 'Not on a phone.')).toHaveLength(1)
    expect(fake.get('KAN-61')?.status).toBe('in_progress')
    expect(host.toasts.at(-1)?.text).toBe('KAN-61 went back')
  })

  it('sent back when the move fails after the words: they are said once', async () => {
    const { host, fake } = await openTicket('KAN-61', programme(), WIDE)
    fake.overrides['ticket::move'] = () => {
      delete fake.overrides['ticket::move']
      throw new HostError('invocation_failed', 'the board file is busy')
    }
    await sends(host, 'Not on a phone.')
    expect(host.toasts.at(-1)?.text).toBe("Couldn't move KAN-61: the board file is busy")
    expect(await sends(host)).toBe('Not on a phone.')
    expect(callsOf(host, 'comment::create')).toHaveLength(1)
    expect(fake.get('KAN-61')?.status).toBe('in_progress')
    // It went: the next time starts from nothing.
    await fake.elsewhere('ticket::move', { id: 'KAN-61', status: 'in_review' })
    await host.tick(500)
    await host.press(onTop(host, 'send-back'))
    await host.settle()
    expect(host.prop(onTop(host, { type: 'TextField' }), 'value')).toBe('')
  })

  it('on a phone’s “For you” it is approved from its card', async () => {
    const { host } = await start({
      fake: programme(),
      now: NOW,
      env: { width: 390 },
      storage: { filters: { projects: ['webhooks'] }, lane: '@you' },
    })
    const row = cards(host, '@you').find((c) => c.ticketKey === 'KAN-61')
    expect(row).toMatchObject({ acts: true, line: 'Ready for you, 6 of 6 met' })
    await host.itemEmit('lane:@you', row?.key, 'approve', 'press', [])
    await host.settle()
    expect(callsOf(host, 'ticket::move')).toEqual([expect.objectContaining({ id: 'ticket-61', status: 'done' })])
  })
})
