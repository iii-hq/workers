/**
 * What stands on `overview::get` where there are two boards: Pulse and the project's page are of the one on screen, and
 * the widgets on Home are always of this machine's.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import {
  callsOf,
  type FakeKanban,
  onTeam,
  onTop,
  type Payload,
  type Started,
  sentenceOf,
  shown,
  start,
  topCard,
} from './fake'
import { NOW, overviewOf, programme } from './world'

const WIDE = { windowClass: 'wide', width: 1320, height: 860, platform: 'macos' } as const

/** This machine's five projects, and a team with one of its own, where Clara's agent works. */
function twoBoards(): FakeKanban {
  const fake = programme()
  const { team, remote } = onTeam()
  const theirs = team as FakeKanban
  const all = overviewOf()
  const ticket = { ...all.working[0].ticket, id: 'team-t1', key: 'TEAM-1', title: 'Login page' }
  theirs.projects = [{ ...fake.projects[0], id: 'apollo', name: 'Apollo' }]
  theirs.overview = (): Payload => ({
    ...structuredClone(all),
    projects: [{ ...structuredClone(all.projects[0]), id: 'apollo', name: 'Apollo' }],
    for_you: [],
    working: [{ ...all.working[0], who: 'backend-engineer', owner: 'clara', project_id: 'apollo', ticket }],
    recent: [{ ...all.recent[0], who: 'backend-engineer', owner: 'clara', project_id: 'apollo', ticket }],
  })
  Object.assign(fake, { team: theirs, remote })
  return fake
}

let host: TestHost
let answers: Started['answers']
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function open(options: Parameters<typeof start>[0] = {}): Promise<FakeKanban> {
  const started = await start({
    fake: twoBoards(),
    env: WIDE,
    now: NOW,
    ...options,
    storage: { view: 'pulse', ...options.storage },
  })
  host = started.host
  answers = started.answers
  return started.fake
}
async function goToBoard(label: string) {
  answers.menus.push(label)
  await host.press('board-switch')
  await host.settle()
}
const TEAM = 'Team board'
const OWN = 'Board of this machine'
const words = (inst = topCard(host)?.inst ?? -1) =>
  host
    .findAll({ type: 'Text' }, { within: host.roots.get(inst) as number })
    .map((n) => String(n.props?.text ?? ''))
    .join('|')
/** What was asked of the overview: whose, for all, or which project. */
const reads = () => callsOf(host, 'overview::get').map((p) => p.project ?? p.board ?? 'local')
const boardOf = () => String(host.prop(onTop(host, 'board-switch'), 'label')).split('.')[0]

describe('pulse', () => {
  it('is of the board on screen, and each keeps its own', async () => {
    await open()
    expect(words()).toContain('Billing migration')
    await goToBoard(TEAM)
    expect(reads()).toEqual(['local', 'team'])
    expect(words()).toContain('Apollo')
    expect(words()).not.toContain('Billing migration')
    await goToBoard(OWN)
    expect(words()).toContain('Billing migration')
    expect(words()).not.toContain('Apollo')
  })

  it('is told of the other board without letting go of what it hears', async () => {
    await open()
    const subs = [...host.subscriptions.keys()]
    const before = callsOf(host, 'board::get').length
    await goToBoard(TEAM)
    expect([...host.subscriptions.keys()]).toEqual(subs)
    expect(callsOf(host, 'board::get').slice(before)).toMatchObject([{ board: 'team' }])
    expect(callsOf(host, 'agent::list')).toHaveLength(2)
  })

  it('says whose agent works and did what', async () => {
    await open({ storage: { board: 'team' } })
    expect(words()).toContain('Backend Engineer · Clara')
    expect(host.findAll({ type: 'Avatar' }).map((n) => n.props?.name)).toContain('Backend Engineer · Clara')
  })

  it('leaves how many agents work on a team’s project to the machine that has its board', async () => {
    await open({ storage: { board: 'team', 'filters:team': { projects: ['apollo'] } } })
    expect(host.prop('project', 'text')).toBe('Apollo')
    const steps = (host.prop('say', 'parts') as (string | Payload)[]).filter((p) => typeof p !== 'string' && p.step)
    expect(steps).toEqual([])
    expect(shown(host, 'no-rule')).toBe(false)
  })

  it('reads the one on screen again when its board changes, and not for the other', async () => {
    const fake = await open({ storage: { board: 'team' } })
    const before = reads().length
    await fake.elsewhere('ticket::update', { id: 'KAN-62', title: 'Rotate the keys' })
    await host.tick(2_000)
    await host.settle()
    expect(reads()).toHaveLength(before)
    await (fake.team as FakeKanban).elsewhere('ticket::update', { id: 'TEAM-1', title: 'Log in' })
    await host.tick(2_000)
    await host.settle()
    expect(reads().slice(before)).toEqual(['team'])
  })
})

describe('the widgets', () => {
  const surface = { size: 'M', w: 296, h: 88 } as const

  it('are about this machine’s board, whichever one the app shows', async () => {
    const fake = await open({ storage: { board: 'team' } })
    expect(words()).toContain('Apollo')
    const inst = await host.mountWidget('waits', {}, surface)
    await host.settle()
    expect(reads()).toEqual(['team', 'local'])
    expect(words(inst)).toContain('How long should both keys work?')
    // The app's own page is still the team's.
    expect(words(host.deck[0].inst)).toContain('Apollo')
    const before = reads().length
    await (fake.team as FakeKanban).elsewhere('ticket::update', { id: 'TEAM-1', title: 'Log in' })
    await host.tick(10_000)
    await host.settle()
    expect(reads().slice(before)).not.toContain('local')
  })

  it('lead to this machine’s board, at their project, also from the team’s', async () => {
    await open({ storage: { board: 'team', filters: { projects: ['billing'] } } })
    expect(boardOf()).toBe(TEAM)
    const [before] = host.deck
    await host.mount('root', { view: 'timeline', project: 'webhooks' })
    await host.unmount(before.inst)
    await host.settle()
    expect(boardOf()).toBe(OWN)
    expect(host.prop('project', 'text')).toBe('Webhooks v2')
    expect(host.prop('views-wide', 'selected')).toBe(1)
  })

  it('open a ticket with the columns and the names of its own board', async () => {
    await open({ storage: { board: 'team' } })
    await host.mount('ticket', { key: 'KAN-58' })
    await host.settle()
    expect(sentenceOf(host, onTop(host, 'state'))).toBe(
      'In review with Backend Engineer, for Signed payloads and Security audit, high priority, of Webhooks v2.',
    )
    expect(host.storage.get('board')).toBe('local')
  })
})
