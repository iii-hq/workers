/**
 * Milestones: the lanes under them, dropping a card on one, the strip over the board, the list by them, and what a
 * person does to one: new, edit, its place, complete, open again, delete.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import {
  type Answers,
  callsOf,
  cards,
  type FakeKanban,
  keysOf,
  laneOrder,
  onTop,
  type Payload,
  shown,
  start,
  topCard,
  unanswered,
} from './fake'
import { NOW, programme } from './world'

const WIDE = { windowClass: 'wide', width: 1320, platform: 'macos' } as const
const ONE = { filters: { projects: ['webhooks'] } }

const open = (
  storage: Payload = {},
  options: Parameters<typeof start>[0] & { change?: (f: FakeKanban) => void } = {},
) => {
  const fake = programme()
  options.change?.(fake)
  return start({ fake, env: WIDE, now: NOW, ...options, storage: { ...ONE, ...storage } })
}
const press = async (host: TestHost, target: Parameters<TestHost['press']>[0]) => {
  await host.press(target)
  await host.settle()
}
const updates = (host: TestHost) => callsOf(host, 'ticket::update')

describe('lanes', () => {
  const byMilestone = { group: 'milestone' }

  it('stand under each open milestone, with its state and how it goes, and none is folded aside', async () => {
    const { host } = await open(byMilestone)
    expect(laneOrder(host)).toEqual(['ms:sp', 'ms:sa', 'ms:ga', 'ms:'])
    expect(host.prop('lanes', 'titles')).toEqual([
      '2. Signed payloads',
      '3. Security audit',
      '4. Dashboard GA',
      'No milestone',
    ])
    expect(host.prop('lanes', 'folded')).toEqual([false, false, false, true])
    // Only what is open; the late one says so, the others when they are due.
    expect(host.prop('lanes', 'counts')).toEqual(['5, 2 days late', '6, due Dec 30', '9, 4 days late', '2'])
    // A ticket of two is a card in each, and each says the other.
    expect(keysOf(host, 'ms:sp')).toContain('KAN-62')
    expect(keysOf(host, 'ms:sa')).toContain('KAN-62')
    const pins = (id: string) => cards(host, id).find((c) => c.ticketKey === 'KAN-62')
    expect(pins('ms:sp')).toMatchObject({ n0: 3, hasN0: true, hasN1: false })
    expect(pins('ms:sa')).toMatchObject({ n0: 2 })
  })

  it('a project without milestones, or no project, stands by state', async () => {
    const { host } = await open({ ...byMilestone, filters: { projects: ['docs'] } })
    expect(laneOrder(host)).toContain('in_progress')
    const all = await open({ ...byMilestone, filters: {} })
    expect(laneOrder(all.host)).toContain('in_progress')
  })

  it('a drop nobody answered for is looked at before it is called a failure', async () => {
    const { host, fake } = await open(byMilestone)
    fake.overrides['ticket::update'] = (p) => {
      delete fake.overrides['ticket::update']
      fake.answer('kanban::ticket::update', p)
      throw unanswered()
    }
    await host.drop('lane:ms:sa', 'ticket-67', 0, 'lane:ms:sp')
    await host.settle()
    expect(keysOf(host, 'ms:sa')).toContain('KAN-67')
    expect(host.toasts.at(-1)?.text).toBe('KAN-67 goes with Security audit')
    fake.overrides['ticket::update'] = () => {
      throw unanswered()
    }
    await host.drop('lane:ms:sa', 'ticket-66', 0, 'lane:ms:sp')
    await host.settle()
    expect(keysOf(host, 'ms:sp')).toContain('KAN-66')
    expect(host.toasts.at(-1)?.text).toBe("KAN-66 doesn't have the change yet. The engine didn't answer in time")
  })

  it('one that came with its milestones in another order is not called a failure', async () => {
    const { host, fake, answers } = await open(byMilestone, {
      change: (f) => f.get('KAN-66')?.milestone_ids.push('ga'),
    })
    answers.confirms.push(true)
    fake.overrides['ticket::update'] = (p) => {
      delete fake.overrides['ticket::update']
      fake.answer('kanban::ticket::update', p)
      fake.get('KAN-66')?.milestone_ids.reverse()
      throw unanswered()
    }
    await host.drop('lane:ms:sa', 'ticket-66', 0, 'lane:ms:sp')
    await host.settle()
    expect(fake.get('KAN-66')?.milestone_ids).toHaveLength(2)
    expect(host.toasts.at(-1)?.text).toBe('KAN-66 goes with Security audit')
  })

  it('a card dropped on another one leaves the first and joins it', async () => {
    const { host } = await open(byMilestone)
    await host.drop('lane:ms:sa', 'ticket-67', 0, 'lane:ms:sp')
    await host.settle()
    expect(updates(host)).toEqual([
      expect.objectContaining({ id: 'ticket-67', remove_milestones: ['sp'], add_milestones: ['sa'] }),
    ])
    expect(keysOf(host, 'ms:sa')).toContain('KAN-67')
    expect(keysOf(host, 'ms:sp')).not.toContain('KAN-67')
    expect(host.toasts.at(-1)?.text).toBe('KAN-67 goes with Security audit')
  })

  it('one of several says what the drop does first, and Cancel changes nothing', async () => {
    const asked: Payload[] = []
    const said = [false, true]
    const { host } = await open(byMilestone, {
      ui: {
        confirm: (args: Payload) => {
          asked.push(args)
          return said.shift() ?? false
        },
      } as never,
    })
    await host.drop('lane:ms:ga', 'ticket-62', 0, 'lane:ms:sp')
    await host.settle()
    expect(asked[0]).toMatchObject({
      title: 'Move KAN-62 to Dashboard GA?',
      message: 'It is in 2 milestones: it leaves Signed payloads and stays in Security audit.',
    })
    expect(updates(host)).toHaveLength(0)
    expect(keysOf(host, 'ms:sp')).toContain('KAN-62')
    await host.drop('lane:ms:ga', 'ticket-62', 0, 'lane:ms:sp')
    await host.settle()
    expect(updates(host)).toHaveLength(1)
    expect(keysOf(host, 'ms:ga')).toContain('KAN-62')
    expect(keysOf(host, 'ms:sa')).toContain('KAN-62')
  })

  it('dropped where it already is, nothing is written; refused, it goes back', async () => {
    const { host, fake } = await open(byMilestone)
    await host.drop('lane:ms:sp', 'ticket-67', 2)
    await host.settle()
    expect(updates(host)).toHaveLength(0)
    fake.overrides['ticket::update'] = () => {
      throw new Error('milestone not found: sa')
    }
    await host.drop('lane:ms:sa', 'ticket-67', 0, 'lane:ms:sp')
    await host.settle()
    expect(keysOf(host, 'ms:sp')).toContain('KAN-67')
    expect(host.toasts.at(-1)).toMatchObject({ kind: 'error' })
  })

  it('refused twice in a row, it is where the worker has it, not where the first drop put it', async () => {
    const { host, fake } = await open(byMilestone)
    fake.hold('ticket::update')
    await host.drop('lane:ms:sa', 'ticket-67', 0, 'lane:ms:sp')
    await host.drop('lane:ms:ga', 'ticket-67', 0, 'lane:ms:sa')
    const refuse = () => new Error('the board file is busy')
    fake.waiting('ticket::update')[0].reject(refuse())
    await host.settle()
    fake.waiting('ticket::update')[1].reject(refuse())
    await host.settle()
    expect(keysOf(host, 'ms:sp')).toContain('KAN-67')
    for (const lane of ['ms:sa', 'ms:ga']) expect(keysOf(host, lane)).not.toContain('KAN-67')
  })

  it('a completed milestone stands there too while a ticket of it is open again', async () => {
    const { host, fake } = await open(byMilestone)
    expect(laneOrder(host)).not.toContain('ms:rp')
    const t = fake.tickets.find((x) => x.status === 'done' && String(x.milestone_ids) === 'rp')
    await fake.elsewhere('ticket::move', { id: t?.id, status: 'todo' })
    await host.tick(1_500)
    expect(laneOrder(host).slice(0, 4)).toEqual(['ms:sp', 'ms:sa', 'ms:ga', 'ms:rp'])
    expect(keysOf(host, 'ms:rp')).toEqual([t?.key])
  })

  it('stand under each person, you first and nobody last, and a drop gives it to them', async () => {
    const { host } = await open({ group: 'who' })
    expect(host.prop('lanes', 'titles')).toEqual([
      'You',
      'Backend Engineer',
      'Frontend Engineer',
      'QA Engineer',
      'product-manager',
      'Nobody yet',
    ])
    await host.drop('lane:who:user', 'ticket-67', 0, 'lane:who:backend-engineer')
    await host.settle()
    expect(updates(host)[0]).toMatchObject({ id: 'ticket-67', assignee: 'user' })
    expect(host.toasts.at(-1)?.text).toBe('You have KAN-67')
    await host.drop('lane:who:', 'ticket-67', 0, 'lane:who:user')
    await host.settle()
    expect(updates(host)[1]).toMatchObject({ assignee: null })
    expect(host.toasts.at(-1)?.text).toBe('Nobody has KAN-67')
  })

  it('are chosen over the board, or in its menu where there is no room, and kept', async () => {
    const { host } = await open()
    await host.select('group', 1)
    expect(host.storage.get('group')).toBe('milestone')
    expect(laneOrder(host)[0]).toBe('ms:sp')
    const started = await open({}, { env: { width: 390 } })
    started.answers.menus.push('Milestone')
    started.answers.menus.unshift('Lanes by…')
    await press(started.host, 'board-menu')
    expect(started.host.storage.get('group')).toBe('milestone')
    expect(laneOrder(started.host)).toContain('ms:sp')
  })
})

describe('the strip over the board', () => {
  it('says how each goes; a touch keeps its tickets, another brings them all back', async () => {
    const { host } = await open()
    expect(host.findAll({ type: 'Card' }).filter((n) => /^ms-/.test(String(n.props?.testTag)))).toHaveLength(4)
    // One is ready and one is the person's own (the question of KAN-58 is a comment of it, that this board has not).
    expect(host.prop('for-you', 'text')).toBe('2 for you')
    await press(host, 'ms-ga')
    await host.tick(1000)
    expect(host.storage.get('filters')).toMatchObject({ milestones: ['ga'] })
    expect(host.prop('ms-ga', 'selected')).toBe(true)
    expect(host.prop('ms-ga', 'tone')).toBeUndefined()
    expect(host.prop('ms-ga', 'a11yLabel')).toMatch(/, picked$/)
    expect(keysOf(host, 'in_review')).toEqual(['KAN-61'])
    await press(host, 'ms-ga')
    await host.tick(1000)
    expect(host.storage.get('filters')).toMatchObject({ milestones: [] })
    expect(keysOf(host, 'in_review').length).toBeGreaterThan(1)
  })

  it('the next one shows beside it, on the narrowest phone too', async () => {
    const width = async (of: number) =>
      (await open({}, { env: { windowClass: 'compact', width: of, platform: 'android' } })).host.prop('ms-ga', 'width')
    expect(await width(320)).toBe(254)
    expect(await width(443)).toBe(278)
  })

  it('all four share the room of a tablet of 13 inches; on one of 11 they scroll, wide enough for their names', async () => {
    const stands = async (window: number) => {
      // On its side, without the app's own bar.
      const env = { windowClass: 'wide', width: window - 86, platform: 'ios' } as const
      const { host } = await open({}, { env })
      return [host.findAll('strip-scroll').length, host.prop('ms-sp', 'width'), host.prop('ms-sp', 'weight')]
    }
    for (const inches13 of [1376, 1366]) expect(await stands(inches13)).toEqual([0, undefined, 1])
    for (const inches11 of [1210, 1194, 1180]) expect(await stands(inches11)).toEqual([1, 278, undefined])
  })

  it('stands at the first one still open, and at the one picked from somewhere else, a finished one too', async () => {
    const phone = { env: { windowClass: 'compact', width: 390, platform: 'ios' } } as const
    const { host, fake, answers } = await open({}, phone)
    const at = () => host.prop('strip-scroll', 'at')
    expect(at()).toBe(1)
    // A touch on a card leaves the strip where it is, and so does the one that lets go of it.
    for (const picked of [['ga'], []]) {
      await press(host, 'ms-ga')
      await host.tick(1000)
      expect(host.storage.get('filters')).toMatchObject({ milestones: picked })
      expect(at()).toBe(1)
    }
    // Picked in the filters, with the board under them; let go of on the strip, it stays there too.
    const chip = async (name: string) => {
      answers.menus.push('Filters')
      await press(host, 'board-menu')
      const found = host.findAll({ type: 'Chip' }).find((n) => String(n.props?.text).includes(name))
      await press(host, found?.id as number)
      await host.back()
      await host.settle()
    }
    await chip('Dashboard GA')
    expect(at()).toBe(3)
    await chip('Retry policy')
    expect(at()).toBe(0)
    await chip('Dashboard GA')
    for (const picked of [[], ['rp'], []]) {
      await press(host, 'ms-rp')
      await host.tick(1000)
      expect(host.storage.get('filters')).toMatchObject({ milestones: picked })
      expect(at()).toBe(0)
    }
    // The first one still open is over: the next one.
    await fake.elsewhere('milestone::complete', { milestone: 'sp', move_open_to: 'sa' })
    answers.menus.push('Refresh')
    await press(host, 'board-menu')
    expect(at()).toBe(2)
  })

  it.each([
    'wide',
    'compact',
  ] as const)('a finished one picked with the lanes by who, where nobody has any of it open: the board says so (%s)', async (windowClass) => {
    const { host } = await open({ group: 'who' }, { env: { ...WIDE, windowClass } })
    expect(host.findAll('no-lanes')).toHaveLength(0)
    await press(host, 'ms-rp')
    // Two wait in the project, and the ring beside it is all of it.
    const said = host.findAll({ type: 'Text' }).map((n) => n.props?.text)
    expect(said.includes('None of these waits for you')).toBe(windowClass === 'wide')
    expect(said).not.toContain('Nothing waits for you')
    expect(host.prop('no-lanes', 'title')).toBe('None like that is open')
    await press(host, 'by-state')
    expect(host.findAll('no-lanes')).toHaveLength(0)
    expect(keysOf(host, 'done')).toHaveLength(14)
  })

  it('a milestone with nothing in it yet does not say that every ticket is done', async () => {
    const { host } = await open(
      { group: 'milestone', lane: 'ms:new' },
      {
        env: { windowClass: 'compact', width: 390, platform: 'ios' },
        change: (f) => {
          const [m] = structuredClone(f.stepsOf('webhooks').slice(-1))
          f.milestones.push({
            ...m,
            id: 'new',
            name: 'Beta',
            n: 5,
            counts: { todo: 0, doing: 0, review: 0, done: 0, total: 0 },
          })
        },
      },
    )
    expect(host.find('empty-lane').props).toMatchObject({ title: 'Nothing in 5. Beta' })
    expect(host.prop('empty-lane', 'description')).toBeUndefined()
  })

  it('another project does not keep the milestone of the one before', async () => {
    const { host, answers } = await open()
    await press(host, 'ms-ga')
    answers.menus.push('Billing migration')
    await press(host, 'project')
    await host.tick(1000)
    expect(host.storage.get('filters')).toMatchObject({ projects: ['billing'], milestones: [] })
  })

  it('is not there for all projects, nor with a worker that knows no milestones, which is asked once', async () => {
    const { host } = await open({ filters: {} })
    expect(host.findAll('strip')).toHaveLength(0)
    const older = await open(
      {},
      {
        change: (f) => {
          f.overview = undefined as never
          f.milestones = undefined as never
        },
      },
    )
    expect(older.host.failed).toBeNull()
    expect(older.host.findAll('strip')).toHaveLength(0)
    expect(keysOf(older.host, 'in_progress').length).toBeGreaterThan(0)
    for (const title of ['One', 'Two']) {
      await older.fake.elsewhere('ticket::update', { id: 'KAN-62', title })
      await older.host.tick(2000)
    }
    expect(callsOf(older.host, 'overview::get')).toHaveLength(1)
  })
})

describe('a new milestone', () => {
  /** From the project's own page, or from anywhere: the sheet itself. */
  const sheet = async (options: Parameters<typeof open>[1] = {}, id?: string) => {
    const started = await open({ view: 'pulse' }, options)
    if (id) {
      started.answers.menus.push('Edit…')
      await press(started.host, `ms-menu-${id}`)
    } else {
      started.answers.menus.push('New milestone')
      await press(started.host, 'board-menu')
    }
    expect(topCard(started.host)?.name).toBe('milestone')
    return started
  }
  const top = (host: TestHost, tag: string) => onTop(host, tag)

  it('has a name, a day that is picked and a place, and is the last one unless said', async () => {
    const { host, answers } = await sheet()
    expect(host.prop(top(host, 'save-milestone'), 'enabled')).toBe(false)
    expect(host.prop(top(host, 'milestone-due'), 'subtitle')).toBe('No date')
    expect(host.prop(top(host, 'milestone-after'), 'subtitle')).toBe('Dashboard GA')
    await host.type(top(host, 'milestone-name'), '  Public launch ')
    await host.type(top(host, 'milestone-text'), 'Everybody can use it.')
    // The day opens two weeks from today, and is never typed.
    await press(host, top(host, 'milestone-due'))
    expect(topCard(host)?.name).toBe('day')
    expect(host.prop(top(host, 'day'), 'value')).toBe('2026-12-29')
    expect(host.findAll('no-day')[0]?.props?.visible).toBe(false)
    await host.emit(top(host, 'day'), 'change', ['2027-01-20'])
    expect(host.prop(top(host, 'day-words'), 'text')).toBe('Wednesday, Jan 20')
    await press(host, top(host, 'save-day'))
    expect(host.prop(top(host, 'milestone-due'), 'subtitle')).toBe('Jan 20')
    answers.menus.push('Signed payloads')
    await press(host, top(host, 'milestone-after'))
    await press(host, top(host, 'save-milestone'))
    expect(callsOf(host, 'milestone::create')).toEqual([
      {
        project: 'webhooks',
        name: 'Public launch',
        description: 'Everybody can use it.',
        target_at: '2027-01-20',
        after: 'sp',
      },
    ])
    expect(topCard(host)?.name).toBe('root')
    expect(host.findAll({ type: 'Text' }).some((n) => n.props?.text === 'Public launch')).toBe(true)
  })

  it('with nothing but a name sends nothing but a name, and first is said', async () => {
    const { host, answers } = await sheet()
    await host.type(top(host, 'milestone-name'), 'Beta')
    answers.menus.push('None, it is the first')
    await press(host, top(host, 'milestone-after'))
    await press(host, top(host, 'save-milestone'))
    expect(callsOf(host, 'milestone::create')).toEqual([{ project: 'webhooks', name: 'Beta', after: null }])
  })

  it('a name past 120 characters is said before it is sent; one that is taken keeps the sheet', async () => {
    const { host } = await sheet()
    await host.type(top(host, 'milestone-name'), 'x'.repeat(121))
    expect(host.findAll('milestone-long')).toHaveLength(1)
    expect(host.prop(top(host, 'save-milestone'), 'enabled')).toBe(false)
    // Emoji count as one, as the worker counts them.
    await host.type(top(host, 'milestone-name'), '🙂'.repeat(120))
    expect(host.findAll('milestone-long')).toHaveLength(0)
    await host.type(top(host, 'milestone-name'), 'signed payloads')
    await press(host, top(host, 'save-milestone'))
    expect(topCard(host)?.name).toBe('milestone')
    expect(host.toasts.at(-1)?.text).toContain('already has a milestone named signed payloads')
    expect(host.prop(top(host, 'milestone-name'), 'value')).toBe('signed payloads')
  })

  it('edited, only what changed is sent; no date takes the date away', async () => {
    const { host, answers } = await sheet(
      { change: (f) => void (f.milestones[2].description = 'What the auditors ask.') },
      'sa',
    )
    expect(host.prop(top(host, 'milestone-text'), 'value')).toBe('What the auditors ask.')
    expect(host.prop(top(host, 'milestone-due'), 'subtitle')).toBe('Dec 30')
    await press(host, top(host, 'milestone-due'))
    await press(host, top(host, 'no-day'))
    answers.menus.push('Dashboard GA')
    await press(host, top(host, 'milestone-after'))
    await press(host, top(host, 'save-milestone'))
    expect(callsOf(host, 'milestone::update')).toEqual([{ milestone: 'sa', target_at: null, order: 4 }])
  })

  it('whose words can’t be read is still changed, without writing over them', async () => {
    const { host } = await sheet(
      { change: (f) => void (f.overrides['milestone::get'] = () => Promise.reject(new Error('slow'))) },
      'sa',
    )
    expect(host.prop(top(host, 'milestone-text'), 'enabled')).toBe(false)
    await host.type(top(host, 'milestone-name'), 'Audit')
    await press(host, top(host, 'save-milestone'))
    expect(callsOf(host, 'milestone::update')).toEqual([{ milestone: 'sa', name: 'Audit' }])
  })
})

describe('a new ticket', () => {
  it('starts in the milestone whose lane is on screen, and leaves it when its project changes', async () => {
    const { host, answers } = await open({ group: 'milestone', lane: 'ms:sa' }, { env: { width: 390 } })
    await press(host, 'new-ticket')
    expect(host.prop(onTop(host, 'new-milestone'), 'subtitle')).toBe('Security audit')
    // It can be in several, in the project's order.
    answers.menus.push('2. Signed payloads')
    await press(host, onTop(host, 'new-milestone'))
    await host.type(onTop(host, 'new-title'), 'Write to the auditors')
    await press(host, onTop(host, 'create'))
    expect(callsOf(host, 'ticket::create').at(-1)).toMatchObject({ project: 'webhooks', milestones: ['sa', 'sp'] })
    await press(host, 'new-ticket')
    await press(host, onTop(host, 'new-project'))
    await host.itemPress(onTop(host, 'pick-list'), 'docs')
    await host.settle()
    expect(host.findAll('new-milestone')).toHaveLength(0)
    await host.type(onTop(host, 'new-title'), 'A page')
    await press(host, onTop(host, 'create'))
    expect(callsOf(host, 'ticket::create').at(-1)).not.toHaveProperty('milestones')
  })
})

describe('what is done to one', () => {
  const act = async (
    { host, answers }: { host: TestHost; answers: Answers },
    id: string,
    menus: string[],
    confirms: boolean[] = [],
  ) => {
    answers.menus.push(...menus)
    answers.confirms.push(...confirms)
    await press(host, `ms-menu-${id}`)
  }

  it('changes places with the one before or after it', async () => {
    const started = await open({ view: 'pulse' })
    await act(started, 'sa', ['Move before Signed payloads'])
    await act(started, 'sa', ['Move after Signed payloads'])
    expect(callsOf(started.host, 'milestone::update')).toEqual([
      { milestone: 'sa', order: 2 },
      { milestone: 'sa', order: 3 },
    ])
  })

  it('completed with open tickets, it asks where they go, and Cancel leaves everything', async () => {
    const started = await open({ view: 'pulse' })
    const { host } = started
    await act(started, 'sp', ['Complete…'])
    await act(started, 'sp', ['Complete…', '3. Security audit'], [false])
    expect(callsOf(host, 'milestone::complete')).toEqual([])
    await act(started, 'sp', ['Complete…', '3. Security audit'], [true])
    await act(started, 'sa', ['Complete…', 'No milestone'], [true])
    expect(callsOf(host, 'milestone::complete')).toEqual([
      { milestone: 'sp', move_open_to: 'sa' },
      { milestone: 'sa', move_open_to: null },
    ])
    expect(host.toasts.at(-1)?.text).toBe('Security audit is completed')
  })

  it('with nothing open it is only asked for sure, and it can be opened again', async () => {
    const started = await open(
      { view: 'pulse' },
      {
        change: (f) => {
          Object.assign(f.milestones[1], { counts: { todo: 0, doing: 0, review: 0, done: 12, total: 12 } })
          for (const t of f.tickets) if (t.milestone_ids.includes('sp')) t.status = 'done'
        },
      },
    )
    const { host, fake } = started
    await act(started, 'sp', ['Complete…'], [true])
    expect(callsOf(host, 'milestone::complete')).toEqual([{ milestone: 'sp' }])
    expect(fake.milestones[1].state).toBe('completed')
    await act(started, 'rp', ['Open again'])
    expect(callsOf(host, 'milestone::reopen')).toEqual([{ milestone: 'rp' }])
  })

  it('deleted, its tickets stay, and it asks first', async () => {
    const started = await open({ view: 'pulse' })
    const { host, fake } = started
    await act(started, 'ga', ['Delete…'])
    expect(callsOf(host, 'milestone::delete')).toEqual([])
    await act(started, 'ga', ['Delete…'], [true])
    expect(callsOf(host, 'milestone::delete')).toEqual([{ milestone: 'ga' }])
    expect(host.findAll('ms-ga')).toHaveLength(0)
    expect(fake.get('KAN-61')?.deleted_at ?? null).toBeNull()
  })

  it('refused, it says why and shows what is there now', async () => {
    const started = await open({ view: 'pulse' })
    started.fake.overrides['milestone::delete'] = () => {
      throw new Error('milestone not found: ga')
    }
    const before = callsOf(started.host, 'overview::get').length
    await act(started, 'ga', ['Delete…'], [true])
    expect(started.host.toasts.at(-1)?.kind).toBe('error')
    expect(callsOf(started.host, 'overview::get').length).toBeGreaterThan(before)
  })

  it('shown on the board, the board is of it', async () => {
    const started = await open({ view: 'pulse' })
    await act(started, 'ga', ['Show on the board'])
    await started.host.tick(1000)
    expect(started.host.storage.get('view')).toBe('board')
    expect(started.host.storage.get('filters')).toMatchObject({ projects: ['webhooks'], milestones: ['ga'] })
  })
})

describe('the list', () => {
  const rows = (host: TestHost) => host.items('list') as Payload[]
  const list = { view: 'list', look: { by: 'milestone' } }

  it('stands under each milestone with a card for it, and a ticket of two stands in its first open one', async () => {
    const { host } = await open(list)
    const heads = rows(host).filter((r) => r.kind !== rows(host).find((x) => x.ticketKey === 'KAN-62')?.kind)
    expect(heads.map((r) => r.heading || r.title)).toEqual(
      expect.arrayContaining(['Signed payloads', 'Security audit', 'Dashboard GA', 'No milestone']),
    )
    expect(rows(host).filter((r) => r.ticketKey === 'KAN-62')).toHaveLength(1)
  })

  it('has a column for it, and several tickets go in one at once', async () => {
    const { host, answers } = await open({ view: 'list' })
    expect(shown(host, 'mark-milestone')).toBe(true)
    expect(rows(host).find((r) => r.ticketKey === 'KAN-67')).toMatchObject({ milestone: 'Signed payloads' })
    expect(rows(host).find((r) => r.ticketKey === 'KAN-69')).toMatchObject({ milestone: 'No milestone' })
    for (const id of ['ticket-69', 'ticket-67']) await host.itemEmit('list', id, { type: 'Checkbox' }, 'change', [true])
    answers.menus.push('4. Dashboard GA')
    await press(host, 'bar-milestone')
    expect(updates(host).map((u) => [u.id, u.add_milestones])).toEqual(
      expect.arrayContaining([
        ['ticket-69', ['ga']],
        ['ticket-67', ['ga']],
      ]),
    )
  })
})
