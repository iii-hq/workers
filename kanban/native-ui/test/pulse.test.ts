/**
 * Pulse: of every project and of one, what is done from it (answering, opening, more agents at once), what it reads
 * and when, and what it says when there is little to say.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import {
  callsOf,
  onTop,
  type Payload,
  type Started,
  sample,
  sentenceOf,
  shown,
  start,
  topCard,
  unanswered,
} from './fake'
import { programme } from './world'

const WIDE = { windowClass: 'wide', width: 1320, platform: 'macos' } as const
const ONE = { filters: { projects: ['webhooks'] } }

const open = (options: Parameters<typeof start>[0] & { change?: (o: Payload) => void } = {}) =>
  start({
    fake: programme(options.change),
    env: WIDE,
    ...options,
    storage: { view: undefined as never, ...options.storage },
  })
const reads = (host: TestHost) => callsOf(host, 'overview::get')
/** Every word on the page. */
const words = (host: TestHost) =>
  host
    .findAll({ type: 'Text' })
    .map((n) => String(n.props?.text ?? ''))
    .join('|')
const press = async (host: TestHost, target: Parameters<TestHost['press']>[0]) => {
  await host.press(target)
  await host.settle()
}

describe('pulse of every project', () => {
  it('is where the app opens, in one read, with a ring for each project', async () => {
    const { host } = await open()
    expect(host.prop('views-wide', 'options')).toEqual(['Pulse', 'Timeline', 'Board', 'List'])
    expect(host.prop('pulse', 'ids')).toEqual([
      ...['you', 'webhooks', 'billing', 'mobile', 'search', 'docs'],
      ...['work', 'news', 'week'],
    ])
    expect(host.prop('you-count', 'text')).toBe('4')
    expect(host.find('ring-webhooks').props).toMatchObject({
      text: '55',
      detail: '24 of 44',
      label: 'Webhooks v2, 24 of 44 done, 4 days late',
    })
    const said = words(host)
    for (const each of [
      '4 days late',
      '1 day early',
      'Quiet for 5 days',
      'No milestones yet',
      'Give it a first milestone',
    ])
      expect(said).toContain(each)
    expect(said).toContain('Due Dec 20,|lands Dec 22')
    expect(reads(host)).toHaveLength(1)
    expect(reads(host)[0]).toMatchObject({ zone: expect.any(String) })
  })

  it('answers a question in place, and says what was said until the board has it', async () => {
    const { host, fake } = await open()
    fake.overrides['question::answer'] = () => ({ outcome: 'answered' })
    // The advice is the one that stands out.
    await press(host, { type: 'Button', text: '30 days', kind: 'primary' })
    expect(callsOf(host, 'question::answer')).toEqual([
      expect.objectContaining({ comment_id: 'ticket-58-ask', answers: [{ header: 'Overlap', choice: '30 days' }] }),
    ])
    expect(words(host)).toContain('You said 30 days')
    expect(host.findAll({ type: 'Button', text: '7 days' })).toHaveLength(0)
  })

  it('a narrow card says who asks and which day in fewer words, and never cuts them', async () => {
    const said = (host: TestHost, key: string) =>
      host
        .findAll({ type: 'Text' }, { within: host.find(`${key}`).id })
        .map((n) => [n.props?.text, n.props?.a11yLabel])
        .at(0)
    const narrow = (await open({ env: { ...WIDE, width: 1354 } })).host
    expect(said(narrow, 'wait-KAN-61')).toEqual(['Ready for you', 'Ready for you'])
    expect(said(narrow, 'wait-KAN-77')).toEqual(['Asks you', 'Backend Engineer asks'])
    expect(said(narrow, 'wait-KAN-72')?.[1]).toBe('Yours, due Friday')
    expect(said(narrow, 'wait-KAN-72')?.[0]).toBe('Yours, Fri')
    expect(said(narrow, 'ask-KAN-58')).toEqual(['Backend Engineer asks', 'Backend Engineer asks'])
    const wide = (await open({ env: { ...WIDE, width: 1840 } })).host
    expect(said(wide, 'wait-KAN-77')?.[0]).toBe('Backend Engineer asks')
    expect(said(wide, 'wait-KAN-72')?.[0]).toBe('Yours, due Friday')
  })

  it('a project’s tile opens its own pulse, and what waits or is worked on opens its ticket', async () => {
    const { host } = await open()
    await press(host, 'wait-KAN-61')
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-61' } })
    await host.back()
    await host.tick(500)
    await press(host, 'project-webhooks')
    expect(host.prop('project', 'text')).toBe('Webhooks v2')
    expect(host.findAll('project-pulse')).toHaveLength(1)
    expect(reads(host).at(-1)).toMatchObject({ project: 'webhooks' })
  })

  it('a burst of changes is one more read, on the board too, which says what waits and takes its time', async () => {
    const { host, fake } = await open()
    for (const id of ['ticket-61', 'ticket-62', 'ticket-58'])
      await fake.elsewhere('ticket::update', { id, title: 'New' })
    await fake.announce('working.updated')
    await host.tick(500)
    expect(reads(host)).toHaveLength(2)
    await host.select('views-wide', 2)
    const before = reads(host).length
    for (const title of ['Newer', 'Newest']) await fake.elsewhere('ticket::update', { id: 'ticket-61', title })
    await host.tick(1000)
    expect(reads(host)).toHaveLength(before)
    await host.tick(1000)
    expect(reads(host)).toHaveLength(before + 1)
    // Back on it, what it had is there at once and it is read again.
    fake.hold('overview::get')
    await host.select('views-wide', 0)
    expect(host.findAll('pulse')).toHaveLength(1)
    expect(reads(host)).toHaveLength(before + 2)
  })

  it('on a phone the rest of what waits unfolds in its place, and the plus asks what is new', async () => {
    const { host, answers } = await open({ env: { width: 390 } })
    expect(host.findAll({ type: 'Card', testTag: 'wait-KAN-61' })).toHaveLength(0)
    expect(host.prop('you-more', 'text')).toBe('3 more: 1 asks, 1 is ready, 1 is yours')
    await press(host, 'you-more')
    expect(host.findAll('wait-KAN-61')).toHaveLength(1)
    answers.menus.push('New project')
    await press(host, 'new-ticket')
    expect(topCard(host)?.name).toBe('new-project')
  })

  it('a word looked for shows the tickets that have it, and none brings the pulse back', async () => {
    const { host } = await open()
    await host.type('search', 'retry')
    await host.tick(300)
    expect(host.findAll('list')).toHaveLength(1)
    await host.type('search', '')
    await host.tick(300)
    expect(host.findAll('pulse')).toHaveLength(1)
    // It was no choice of view.
    expect(host.storage.get('view') ?? 'pulse').toBe('pulse')
  })
})

describe('a word looked for', () => {
  it('brings back what was there also when the search field moved meanwhile', async () => {
    const { host } = await open({ env: { ...WIDE, width: 1050 }, storage: { view: 'timeline' } })
    if (!host.findAll('search').length) await press(host, 'search-toggle')
    await host.type('search', 'retry')
    await host.tick(300)
    expect(host.findAll('list')).toHaveLength(1)
    await host.type('search', '')
    await host.tick(300)
    expect(host.findAll('list')).toHaveLength(0)
    expect(host.prop('views-wide', 'selected')).toBe(1)
  })
})

describe('what the header has room for', () => {
  it('the name keeps its width: the search, then the lanes or the time, then the views go to their other place', async () => {
    const bar = async (view: string, width: number) => {
      const { host } = await open({ storage: { view, ...(view === 'board' ? ONE : {}) }, env: { ...WIDE, width } })
      const slots = host.tree()?.slots ?? {}
      const inIt = [...slots.leading, ...slots.actions].map((n) => n.id)
      return ['views-wide', view === 'board' ? 'group' : 'span', 'search'].filter((tag) =>
        inIt.some((id) => host.findAll(tag, { within: id }).length),
      )
    }
    expect(await bar('board', 1320)).toEqual(['views-wide', 'group', 'search'])
    expect(await bar('board', 1200)).toEqual(['views-wide', 'group'])
    expect(await bar('board', 1000)).toEqual(['views-wide', 'search'])
    expect(await bar('board', 900)).toEqual(['views-wide'])
    expect(await bar('board', 750)).toEqual([])
    expect(await bar('timeline', 1320)).toEqual(['views-wide', 'span', 'search'])
    expect(await bar('timeline', 1050)).toEqual(['views-wide', 'span'])
    expect(await bar('timeline', 900)).toEqual(['views-wide'])
    expect(await bar('timeline', 750)).toEqual([])
  })
})

describe('pulse of one project', () => {
  it('an arc picked is told in the middle and lights its milestone; a block opens its ticket', async () => {
    const { host } = await open({ storage: ONE })
    expect(host.prop('ring-webhooks', 'text')).toBe('55')
    await host.select('ring-webhooks', 'sp')
    expect(host.find('ring-webhooks').props).toMatchObject({ text: '7', unit: '/12', detail: 'Signed payloads' })
    // `selected`, never a tone: an app keeps what is empty in sight on a card that is selected (U14), on no other.
    expect(host.prop('ms-sp', 'selected')).toBe(true)
    expect(host.prop('ms-sp', 'tone')).toBeUndefined()
    expect(host.prop('ms-rp', 'selected')).toBeFalsy()
    expect(host.findAll({ type: 'Text' }).map((n) => n.props?.a11yLabel)).toContain('Signed payloads, picked')
    await press(host, 'ms-sp')
    expect(host.prop('ring-webhooks', 'text')).toBe('55')
    const items = host.prop('blocks-sp', 'items') as { id: string; state: string; ask?: boolean; live?: boolean }[]
    expect(items.map((b) => b.state)).toEqual([
      ...Array(7).fill('done'),
      ...['review', 'doing', 'doing', 'doing', 'todo'],
    ])
    expect(items.filter((b) => b.ask)).toHaveLength(1)
    await host.select('blocks-sp', items[8].id)
    await host.settle()
    expect(topCard(host)?.name).toBe('ticket')
  })

  it('tries more agents without changing anything, and changes the rules once they were read', async () => {
    const { host, fake, answers } = await open({ storage: ONE })
    expect(sentenceOf(host, 'say')).toBe('With 4 agents it lands on Jan 9, 4 days late.')
    const week = /Done each week\|([^|]+)/.exec(words(host))?.[1]
    expect(week).toMatch(/ a week$/)
    await host.step('say', 'agents', 1)
    await host.step('say', 'agents', 1)
    await host.tick(300)
    // Two touches were one question.
    expect(reads(host).filter((p) => p.agents)).toEqual([expect.objectContaining({ project: 'webhooks', agents: 6 })])
    expect(callsOf(host, 'project::agents')).toEqual([{ project: 'webhooks', agents: 6, dry_run: true }])
    expect(sentenceOf(host, 'say')).toBe('With 6 agents it lands on Jan 5, on time.')
    expect(host.prop('let-agents', 'text')).toBe('Let 6 agents work at once')

    // Read and refused.
    await press(host, 'let-agents')
    expect(host.dialogs.at(-1)).toMatchObject({
      title: '6 agents at once on Webhooks v2?',
      message: 'The dispatch rules that name it change. Backend Engineer: 3 to 5. QA Engineer: 1.',
    })
    expect(fake.rules.webhooks.map((r) => r.max)).toEqual([3, 1])
    answers.confirms.push(true)
    await press(host, 'let-agents')
    expect(fake.rules.webhooks.map((r) => r.max)).toEqual([5, 1])
    expect(host.findAll('let-agents')).toHaveLength(0)
    // The day the trial said is the day there is; what is done each week is what was done.
    expect(sentenceOf(host, 'say')).toBe('With 6 agents it lands on Jan 5, on time.')
    expect(words(host)).toContain(`Done each week|${week}`)

    await host.step('say', 'agents', -1)
    await press(host, 'keep-agents')
    await host.tick(300)
    expect(sentenceOf(host, 'say')).toBe('With 6 agents it lands on Jan 5, on time.')
    expect(callsOf(host, 'project::agents').filter((p) => !p.dry_run)).toHaveLength(1)
  })

  it('the rules that change are the ones the person read: changed meanwhile, nothing is written', async () => {
    const { host, fake, answers } = await open({ storage: ONE })
    await host.step('say', 'agents', 1)
    await host.tick(300)
    // Another person gave one more to the first rule.
    fake.rules.webhooks[0].max += 1
    answers.confirms.push(true)
    await press(host, 'let-agents')
    expect(callsOf(host, 'project::agents').filter((p) => !p.dry_run)).toEqual([])
    expect(host.toasts.at(-1)?.text).toBe(
      'The rules changed while you were reading them. Nothing was changed: look again',
    )
    // The next time it says them as they are.
    answers.confirms.push(true)
    await press(host, 'let-agents')
    expect(host.dialogs.at(-1)).toMatchObject({ message: expect.stringContaining('Backend Engineer: 4.') })
    expect(callsOf(host, 'project::agents').filter((p) => !p.dry_run)).toHaveLength(1)
  })

  it('a change of the agents nobody answered for is looked at before it is called a failure', async () => {
    const { host, fake, answers } = await open({ storage: ONE })
    /** The next write: made, or not, and nobody says so. */
    const doubt = (made: boolean) => {
      fake.overrides['project::agents'] = (p) => {
        delete fake.overrides['project::agents']
        const answer = p.dry_run || made ? fake.answer('kanban::project::agents', p) : null
        if (p.dry_run) doubt(made)
        else throw unanswered()
        return answer
      }
    }
    await host.step('say', 'agents', 1)
    await host.tick(300)
    doubt(false)
    answers.confirms.push(true)
    await press(host, 'let-agents')
    expect(host.toasts.at(-1)?.text).toBe("It has 4 agents now. The engine didn't answer in time")
    // The number that was tried is still there to be tried again.
    expect(host.prop('let-agents', 'text')).toBe('Let 5 agents work at once')
    doubt(true)
    answers.confirms.push(true)
    await press(host, 'let-agents')
    expect(host.toasts.at(-1)).toMatchObject({ text: 'Webhooks v2: 5 agents at once', kind: 'success' })
    expect(host.findAll('let-agents')).toHaveLength(0)
  })

  it('a number the rules can’t have says why', async () => {
    const { host, fake } = await open({ storage: ONE })
    fake.overrides['project::agents'] = () => {
      throw new HostError('invocation_failed', 'agents must be from 2 to 99, got 1')
    }
    await host.step('say', 'agents', -1)
    await host.tick(300)
    expect(host.prop('agents-refused', 'text')).toBe('agents must be from 2 to 99, got 1')
    expect(host.prop('let-agents', 'enabled')).toBe(false)
  })

  it('without a rule there are no signs, and one line says why', async () => {
    const { host } = await open({ storage: { filters: { projects: ['mobile'] } } })
    expect(sentenceOf(host, 'say')).toBe('It lands on Dec 22, 1 day early.')
    expect(shown(host, 'no-rule')).toBe(true)
    expect(JSON.stringify(host.prop('say', 'parts'))).not.toContain('step')
  })

  it('without a milestone it asks for one; tickets of no project send to the list', async () => {
    const { host } = await open({ storage: { filters: { projects: ['docs'] } } })
    expect(host.findAll('first-milestone')).toHaveLength(1)
    const fake = programme()
    for (let i = 0; i < 9; i++) fake.projects.push({ id: `x${i}`, name: `More ${i}`, archived_at: null })
    const { host: none, answers } = await open({ fake })
    answers.menus.push('More projects…')
    await press(none, 'project-menu')
    await none.itemPress(onTop(none, 'pick-list'), 'none')
    await none.settle()
    expect(none.findAll('no-project')).toHaveLength(1)
    expect(reads(none)).toHaveLength(1)
    await press(none, 'to-list')
    expect(none.prop('views-wide', 'selected')).toBe(3)
  })
})

describe('what a finger can reach', () => {
  it('no sign is smaller than 32, and on the narrowest phone the ring leaves its words their room', async () => {
    for (const env of [{ width: 320 }, { width: 390 }, WIDE])
      for (const storage of [ONE, {}]) {
        const { host } = await open({ env, storage: { ...storage, view: 'pulse' } })
        const small = host
          .findAll({ type: 'IconButton' })
          .filter((n) => Number(n.props?.size ?? 36) < 32)
          .map((n) => n.props?.testTag)
        expect(small).toEqual([])
        host.dispose()
      }
    const size = async (width: number) => {
      const { host } = await open({ env: { width }, storage: ONE })
      const ring = Number(host.findAll({ type: 'Ring' })[0].props?.size)
      host.dispose()
      return ring
    }
    expect(await size(390)).toBe(180)
    // 288 less the ring and the gap: 130 for a square, "In progress" and its number.
    expect(await size(320)).toBe(140)
  })
})

describe('pulse when there is little to say', () => {
  it('nothing waits, nobody works, nothing happened', async () => {
    const { host } = await open({
      change: (o) => {
        for (const key of ['for_you', 'working', 'recent']) o[key] = []
      },
    })
    expect(host.prop('you-count', 'text')).toBe('0')
    expect(host.findAll('nothing-waits')).toHaveLength(1)
    expect(host.findAll('nobody-works')).toHaveLength(1)
    expect(words(host)).toContain('Nothing happened yet.')
    // Two lines need no room for the cards that aren't there.
    const height = (h: TestHost) => (h.prop('pulse', 'layouts') as Payload[])[2].rows[0].height
    expect(height(host)).toBeLessThan(120)
    expect(height((await open()).host)).toBeGreaterThan(200)
  })

  it('of more milestones than a ring has arcs for, the last one is the last arc', async () => {
    const { host } = await open({
      storage: ONE,
      change: (o) => {
        const [p] = o.projects
        const [, m] = p.milestones
        p.milestones = Array.from({ length: 30 }, (_, i) => ({ ...m, id: `m${i}`, n: i + 1, name: `Step ${i + 1}` }))
      },
    })
    const arcs = host.findAll({ type: 'Ring' })[0].props?.arcs as { id: string }[]
    expect(arcs).toHaveLength(24)
    expect([arcs[0].id, arcs[22].id, arcs[23].id]).toEqual(['m0', 'm22', 'm29'])
  })

  it('of more milestones than a page has tiles, the first completed ones are left out, and it says how many', async () => {
    const { host } = await open({
      storage: ONE,
      change: (o) => {
        const [done, , , last] = o.projects[0].milestones
        o.projects[0].milestones = Array.from({ length: 70 }, (_, i) => ({
          ...(i < 20 ? done : last),
          id: `m${i}`,
          n: i + 1,
        }))
      },
    })
    await host.tick(200)
    const tiles = host.prop('project-pulse', 'ids') as string[]
    expect(tiles.length).toBeLessThanOrEqual(64)
    expect(tiles.filter((id) => /^m\d/.test(id))).toEqual(Array.from({ length: 56 }, (_, i) => `m${i + 14}`))
    expect(host.prop('more-milestones', 'text')).toBe('and 14 more milestones')
    expect(shown(host, 'news')).toBe(true)
  })

  it('a long name gives way to its number, which stays whole', async () => {
    const long = 'A milestone somebody named with a whole sentence'
    const { host } = await open({
      change: (o) => {
        o.projects[1].milestones[1].name = long
      },
    })
    const name = (text: string) => host.findAll({ type: 'Text' }).find((n) => n.props?.text === text)?.props
    expect(name(long)?.weight).toBe(1)
    expect(name('Last details')?.weight).toBeUndefined()
  })

  it('no project yet: it says what one is, and makes it', async () => {
    const { host, fake } = await open({
      change: (o) => {
        o.projects = []
      },
    })
    await press(host, 'new-first-project')
    await host.type('project-name', 'Search v3')
    await press(host, 'create-project')
    expect(callsOf(host, 'project::create')).toEqual([expect.objectContaining({ name: 'Search v3' })])
    expect(fake.projects.at(-1)).toMatchObject({ name: 'Search v3' })
    expect(topCard(host)?.name).toBe('root')
  })

  it('a project that was just made has its name, also when the board can’t be read after it', async () => {
    const { host, fake } = await open({
      change: (o) => {
        o.projects = []
      },
    })
    fake.overrides['board::get'] = () => {
      throw unanswered()
    }
    await press(host, 'new-first-project')
    await host.type('project-name', 'Search v3')
    await press(host, 'create-project')
    expect(host.prop('project', 'text')).toBe('Search v3')
  })

  it('a worker older than it says to update it, and the board and the list work', async () => {
    const { host } = await open({ fake: sample() })
    expect(host.findAll('older-worker')).toHaveLength(1)
    await press(host, 'to-board')
    expect(host.findAll('lanes')).toHaveLength(1)
    await host.select('views-wide', 3)
    expect(host.findAll('list')).toHaveLength(1)
  })

  it('a first read that failed says it once, with nothing turning under it', async () => {
    for (const view of ['pulse', 'timeline'] as const) {
      const fake = programme()
      fake.hold('overview::get')
      const { host } = await open({ fake, storage: { view } })
      expect(host.findAll({ type: 'Spinner' })).toHaveLength(1)
      fake.waiting('overview::get')[0].reject(new HostError('timeout', 'timed out'))
      await host.settle()
      expect(host.findAll('pulse-error')).toHaveLength(1)
      expect(host.findAll({ type: 'Spinner' })).toHaveLength(0)
      host.dispose()
    }
  })

  it('why a project could not be read goes with it: the next one is being read', async () => {
    const fake = programme()
    const { host, answers } = await open({ fake, storage: ONE })
    fake.hold('overview::get')
    const choose = async (name: string) => {
      answers.menus.push(name)
      await press(host, 'project')
    }
    // Only the project's own answers: what every project's says of it would be there at once.
    await choose('Billing migration')
    fake.waiting('overview::get').at(-1)?.reject(new HostError('timeout', 'timed out'))
    await host.settle()
    expect(host.findAll('pulse-error')).toHaveLength(1)
    await choose('Search v2')
    expect(host.findAll('pulse-error')).toHaveLength(0)
    expect(host.findAll('pulse-loading')).toHaveLength(1)
    fake.waiting('overview::get').at(-1)?.reject(new HostError('timeout', 'timed out'))
    await host.settle()
    expect(host.findAll('pulse-loading')).toHaveLength(0)
    // Asked for again, it says that it is being read.
    expect(host.prop('pulse-retry', 'loading')).toBe(false)
    await press(host, 'pulse-retry')
    expect(host.prop('pulse-retry', 'loading')).toBe(true)
    const last = fake.waiting('overview::get').at(-1)
    last?.resolve(fake.answer('kanban::overview::get', last.payload))
    await host.settle()
    expect(host.findAll('pulse-error')).toHaveLength(0)
    expect(host.findAll('project-pulse')).toHaveLength(1)
  })

  it('a read that fails says why with Retry; later ones keep what is on screen', async () => {
    const fake = programme()
    const answer = fake.overview
    fake.overview = () => {
      throw new HostError('timeout', 'timed out')
    }
    const { host } = await open({ fake })
    expect(host.find('pulse-error').props).toMatchObject({ detail: "The engine didn't answer in time" })
    fake.overview = answer
    await press(host, 'pulse-retry')
    expect(host.findAll('pulse')).toHaveLength(1)
    fake.overview = () => {
      throw new HostError('connection_lost', 'gone')
    }
    await fake.elsewhere('ticket::update', { id: 'ticket-61', title: 'New' })
    await host.tick(500)
    expect(host.findAll('pulse')).toHaveLength(1)
  })
})

describe('the runs of the agent kits', () => {
  it('stand apart: not in the pulse, and behind one line of the menu', async () => {
    const fake = programme((o) => {
      if (o.projects.length > 1)
        o.projects.push({ ...structuredClone(o.projects[4]), id: 'run', name: 'Run 12', kind: 'run' })
    })
    fake.projects.push({ id: 'run', name: 'Run 12', color: null, lead: 'deepwork', archived_at: null })
    const { host, answers }: Started = await open({ fake })
    expect(host.prop('pulse', 'ids')).not.toContain('run')
    answers.menus.push('Agent runs…')
    await press(host, 'project-menu')
    const labels = (host.menus.at(-1) as unknown as { actions: { label: string; hint?: string }[] }).actions
    expect(labels.map((a) => a.label)).not.toContain('Run 12')
    expect(labels.at(-1)).toMatchObject({ label: 'Agent runs…', hint: '1' })
    expect(host.items(onTop(host, 'pick-list')).map((r) => (r as { title: string }).title)).toEqual(['Run 12'])
    await host.itemPress(onTop(host, 'pick-list'), 'run')
    await host.settle()
    expect(host.prop('project', 'text')).toBe('Run 12')
  })
})
