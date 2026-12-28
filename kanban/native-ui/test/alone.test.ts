/**
 * A tab of the Viewer: one ticket with no root under it, whether or not the app's own screen is there too. It reads what
 * the root would have, has nothing beside it to go to, and what is touched opens over it.
 */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import {
  boardReads,
  callsOf,
  itemOf,
  onTop,
  type Payload,
  type Started,
  sentenceOf,
  shown,
  start,
  topCard,
} from './fake'
import { NOW, programme } from './world'

const TAB = { width: 464, height: 860 }
const WIDE = { windowClass: 'wide', width: 1320, height: 860, platform: 'macos' } as const
const KAN58 = 'In review with Backend Engineer, for Signed payloads and Security audit, high priority, of Webhooks v2.'

let host: TestHost
let answers: Started['answers']
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

/** A tab at `key`; `root`: with the app's own screen there too, at Pulse. */
async function tab(key: string, options: Parameters<typeof start>[0] & { root?: boolean; bare?: boolean } = {}) {
  const { root, bare, ...rest } = options
  const started = await start({ fake: programme(), env: TAB, now: NOW, mount: !!root, ...rest })
  host = started.host
  answers = started.answers
  await host.mount('ticket', { key, ...(!bare && { alone: true }) })
  await host.settle()
  return started.fake
}
const reads = () => callsOf(host, 'overview::get').map((p) => p.project ?? '')
const words = () => {
  const root = host.roots.get(topCard(host)?.inst ?? -1) as number
  return host.findAll({ type: 'Text' }, { within: root }).map((n) => String(n.props?.text ?? ''))
}
const shortcuts = () => (host.prop(onTop(host, 'ticket'), 'shortcuts') as unknown[] | undefined) ?? []
const seen = (tag: string) => {
  const root = host.roots.get(topCard(host)?.inst ?? -1) as number
  return host.findAll(tag, { within: root }).filter((n) => n.props?.visible !== false).length > 0
}

describe('a ticket that stands alone', () => {
  it('reads what the root would have, and says names, its question and its days', async () => {
    const fake = programme()
    fake.ask('KAN-58', {
      header: 'Overlap',
      question: 'How long should both keys work?',
      options: ['7 days', '30 days'],
    })
    await tab('KAN-58', { fake })
    expect(sentenceOf(host, 'state')).toBe(KAN58)
    expect(words()).toContain('Backend Engineer asks')
    expect(words()).toContain('How long should both keys work?')
    expect(host.prop('ticket', 'title')).toBe('KAN-58')
    expect(host.prop('ticket', 'subtitle') ?? null).toBeNull()
    // One project's answer, one part of the board, and nothing of the questions of the others.
    expect(reads()).toEqual(['webhooks'])
    expect(boardReads(host)).toEqual([{ limit: 50 }])
    // Its milestones are of that answer.
    expect((host.items('conversation') as Payload[]).filter((i) => i.isMilestone).map((i) => i.heading)).toEqual([
      'Signed payloads',
      'Security audit',
    ])
  })

  it('says nothing in ids while the names are on their way, and opens without them when they fail', async () => {
    const fake = programme()
    fake.hold('board::get')
    await tab('KAN-58', { fake })
    expect(host.findAll('state')).toHaveLength(0)
    expect(host.findAll('ticket-loading')).toHaveLength(1)
    fake.waiting('board::get')[0].reject(new HostError('timeout', 'timed out'))
    await host.settle()
    expect(sentenceOf(host, 'state')).toContain('of a project.')
    expect(sentenceOf(host, 'state')).not.toContain('gone')
  })

  it('with no project it still knows what day it is', async () => {
    const fake = programme((o) => {
      // 14 hours ahead of UTC: there it is the 16th already.
      o.offsets = [[0, 14 * 60]]
    })
    const { key } = fake.add({
      id: 'lone',
      key: 'KAN-901',
      title: 'Alone',
      status: 'todo',
      assignee: 'user',
      due_at: '2026-12-16',
    })
    await tab(key, { fake })
    expect(reads()).toEqual([''])
    expect(sentenceOf(host, 'state')).toContain('due today')
  })

  it('has no arrows, no shortcuts and no list, also with the app open elsewhere, and a page over the root has them', async () => {
    for (const env of [TAB, WIDE])
      for (const root of [false, true]) {
        await tab('KAN-58', { env, root })
        const page = [seen('previous'), seen('next'), seen('side-list'), seen('others'), shortcuts().length]
        expect([env.width, root, ...page]).toEqual([env.width, root, false, false, false, false, 0])
        await host.press(onTop(host, 'ticket-menu'))
        await host.settle()
        const menu = host.menus.at(-1) as Payload
        const labels = menu.actions.map((a: Payload) => a.label)
        expect(labels[0]).toBe('Open its project')
        expect(labels).not.toContain('Previous ticket')
        host.dispose()
      }
    // What the host puts over the root says nothing: it is as it was.
    await tab('KAN-58', { env: WIDE, root: true, bare: true })
    expect([seen('previous'), seen('next'), seen('side-list'), seen('others'), shortcuts().length]).toEqual([
      true,
      true,
      true,
      true,
      2,
    ])
  })

  it('follows the board without the root, and goes on when the root goes', async () => {
    const fake = await tab('KAN-58', { root: true })
    await host.unmount(host.deck[0].inst)
    await host.settle()
    await fake.elsewhere('ticket::update', { id: 'ticket-58', title: 'Signed by both keys' })
    await host.tick(2_000)
    expect(host.prop('title', 'text')).toBe('Signed by both keys')
    // Seen again after a while, it is read again.
    const before = callsOf(host, 'board::get').length
    await host.env({ visible: false })
    await host.env({ visible: true })
    await host.settle()
    expect(callsOf(host, 'board::get').length).toBe(before + 1)
  })

  it('one that is ready is approved there', async () => {
    const fake = await tab('KAN-61')
    expect(words().some((w) => /^Ready for you\. All 6 points are met\.$/.test(w))).toBe(true)
    await host.press('approve')
    await host.settle()
    expect(fake.get('KAN-61')?.status).toBe('done')
    expect(host.findAll('ready')).toHaveLength(0)
  })

  it('opens a parent, a subtask and a ticket of its words over it, each of them alone', async () => {
    const fake = programme()
    const own = fake.get('KAN-58') as Payload
    const { key: child } = fake.add({
      id: 'part',
      key: 'KAN-902',
      title: 'A part of it',
      status: 'todo',
      parent_id: own.id,
      project_id: 'webhooks',
    })
    await tab(child, { fake, root: true })
    await host.press(onTop(host, 'parent'))
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-58', alone: true } })
    expect(shortcuts()).toEqual([])
    const list = onTop(host, 'conversation')
    const row = (host.items(list) as Payload[]).find((i) => i.open === child) as Payload
    await host.itemPress(list, row.key as string, { type: 'ListRow' })
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: child, alone: true } })
  })
})

describe('what a ticket of a tab belongs to', () => {
  const openMilestone = async () => {
    await host.itemPress(onTop(host, 'conversation'), itemOf(host, '@msp')?.key as string, 'part-of')
    await host.settle()
    await host.tick(1_000)
  }

  it('opens over it: the project, with the milestone that was touched picked, whatever the app shows', async () => {
    await tab('KAN-58', { root: true })
    await openMilestone()
    expect(topCard(host)).toMatchObject({
      name: 'project',
      params: { project: 'webhooks', milestone: 'sp', alone: true },
    })
    expect(host.prop('own-project', 'title')).toBe('Webhooks v2')
    expect(host.prop('ms-sp', 'selected')).toBe(true)
    const ring = host.findAll({ type: 'Ring' }, { within: onTop(host, 'project-pulse') })[0].props
    expect((ring?.arcs as Payload[] | undefined)?.map((a) => a.id)).toEqual(['rp', 'sp', 'sa', 'ga'])
    // The root stays where it was, at every project.
    expect(host.storage.get('filters') ?? null).toBeNull()
    await host.press('ask-KAN-58')
    await host.settle()
    expect(topCard(host)).toMatchObject({ name: 'ticket', params: { key: 'KAN-58', alone: true } })
  })

  it('from the bar of a wide tab, and from the menu of a narrow one', async () => {
    await tab('KAN-58', { env: WIDE })
    await host.press('its-project')
    await host.settle()
    expect(topCard(host)?.params).toEqual({ project: 'webhooks', alone: true })
    host.dispose()
    await tab('KAN-58')
    answers.menus.push('Open its project')
    await host.press('ticket-menu')
    await host.settle()
    expect(topCard(host)?.params).toEqual({ project: 'webhooks', alone: true })
  })

  it('a milestone offers no board there', async () => {
    await tab('KAN-58')
    const menu = () => (host.menus.at(-1) as Payload).actions.map((a: Payload) => a.label)
    await host.itemEmit('conversation', itemOf(host, '@msp')?.key as string, 'part-of', 'longPress', [])
    await host.settle()
    expect(menu()).toContain('Edit…')
    expect(menu()).not.toContain('Show on the board')
    await openMilestone()
    await host.press('ms-menu-sp')
    await host.settle()
    expect(menu()).not.toContain('Show on the board')
  })

  it('beside the ticket of a wide tab it opens, and has its menu, as in the conversation', async () => {
    await tab('KAN-58', { env: WIDE })
    const card = host.findAll('part-of', { within: onTop(host, 'about') })[0].id
    await host.emit(card, 'longPress', [])
    await host.settle()
    expect((host.menus.at(-1) as Payload).title).toBe('2. Signed payloads')
    await host.press(card)
    await host.settle()
    expect(topCard(host)?.params).toEqual({ project: 'webhooks', milestone: 'sp', alone: true })
  })

  it('from a ticket over the root, "Show on the board" goes to the board', async () => {
    ;({ host, answers } = await start({ fake: programme(), env: TAB, now: NOW, storage: { view: 'pulse' } }))
    await host.press('ask-KAN-58')
    await host.settle()
    answers.menus.push('Show on the board')
    await host.itemEmit('conversation', itemOf(host, '@msp')?.key as string, 'part-of', 'longPress', [])
    await host.settle()
    expect(topCard(host)?.name).toBe('root')
    expect(shown(host, 'lanes')).toBe(true)
  })

  it('says when the project is gone, and why it could not be read, with Retry', async () => {
    const fake = programme()
    const { overview } = fake
    let how: 'gone' | 'late' | null = 'late'
    fake.overview = (p) => {
      if (how === 'late') throw new HostError('timeout', 'timed out')
      if (how === 'gone') throw new HostError('invocation_failed', 'project not found: webhooks')
      return overview?.(p)
    }
    const started = await start({ fake, env: TAB, now: NOW, mount: false })
    host = started.host
    await host.mount('project', { project: 'webhooks', alone: true })
    await host.settle()
    expect(host.findAll('own-error')).toHaveLength(1)
    expect(host.findAll({ type: 'Spinner' })).toHaveLength(0)
    how = null
    await host.press('own-retry')
    await host.settle()
    expect(host.findAll('project-pulse')).toHaveLength(1)
    how = 'gone'
    await fake.elsewhere('ticket::update', { id: 'ticket-58', title: 'News' })
    await host.tick(3_000)
    expect(host.findAll('own-gone')).toHaveLength(1)
    expect(host.findAll('project-pulse')).toHaveLength(0)
  })

  it('more agents are tried and let work from there', async () => {
    const fake = await tab('KAN-58')
    await openMilestone()
    await host.emit('say', 'change', ['agents', 1])
    await host.tick(500)
    const before = reads().length
    answers.confirms.push(true)
    await host.press('let-agents')
    await host.settle()
    expect(callsOf(host, 'project::agents').some((p) => !p.dry_run && p.agents === 5)).toBe(true)
    // What it shows is read again, by the one page that shows it and the ticket under it.
    expect(new Set(reads().slice(before))).toEqual(new Set(['webhooks']))
    expect(fake.rules.webhooks.length).toBeGreaterThan(0)
  })
})
