/** The people in a conversation: who wrote, who is named, and how the other one is. */
import { describe, expect, test } from 'vitest'
import type { ActivityItem } from '../../ui/src/api'
import { draws13, message, open, person, world } from './fake'

const ana = { name: 'ana', display_name: 'Ana Souza' }
const bia = { name: 'bia', display_name: 'Bia Ramos' }
const lima = { name: 'ana.lima', display_name: 'Ana Souza Lima' }
const team = () => {
  const w = world()
  w.status = { ...w.status, me: ana }
  w.people = [person(ana), person(bia), person(lima)]
  return w
}
const into = async (w: ReturnType<typeof world>, id = 'general') => {
  const opened = await open(w)
  await opened.host.itemPress('conversations', id)
  await opened.host.tick(20)
  return opened
}
const words = async (...texts: string[]) => {
  const w = team()
  w.messages = texts.map((text, i) => message(`m${i}`, i + 1, text, { person: bia }))
  const { host } = await into(w)
  return texts.map((_, i) =>
    (host.items('messages') as { key: string; text: string }[]).find((r) => r.key === `m${i}`)?.text.trim(),
  )
}
/** Where the app draws a name as one, one's own needs no more. */
const ANA = draws13 ? '[@Ana Souza](person:ana)' : '[**@Ana Souza**](person:ana)'
const BIA = '[@Bia Ramos](person:bia)'

describe('who is named', () => {
  test('is read by the whole name, whether it was typed or not, and oneself stands out', async () => {
    expect(
      await words('@ana look', '@Ana Souza look', 'ask @bia, or @Bia Ramos.', '@Ana Souza Lima and @ana.lima.'),
    ).toEqual([
      `${ANA} look`,
      `${ANA} look`,
      `ask ${BIA}, or ${BIA}.`,
      '[@Ana Souza Lima](person:ana.lima) and [@Ana Souza Lima](person:ana.lima).',
    ])
    expect(await words('@channel and @here', '@Ana Souzada', '@nobody')).toEqual([
      '**@channel** and **@here**',
      // Nor does the worker take it for one of them.
      '@Ana Souzada',
      '@nobody',
    ])
  })

  test('is nobody in code, in an address or in a link', async () => {
    const texts = ['`@ana` and\n```\n@ana\n```', 'a@ana.dev', 'https://a.dev/@ana', '[to @ana](https://a.dev)']
    const shown = await words(...texts)
    expect(shown.join('\n')).not.toContain('Souza')
  })

  test('is on their page after a press, and nonsense leads nowhere', async () => {
    const w = team()
    w.messages = [message('m', 1, '@bia or [this](person:%zz)', { person: bia })]
    const { host } = await into(w)
    const press = async (href: string) => {
      await host.itemEmit('messages', 'm', { testTag: 'words' }, 'link', [href])
      await host.tick(20)
    }
    await press('person:%zz')
    expect(host.findAll('person')).toHaveLength(0)
    await press('person:bia')
    expect(host.prop('person', 'title')).toBe('Bia Ramos')
    expect(host.opened).toEqual([])
  })

  test('is read so in the lists, too', async () => {
    const w = team()
    const said = message('m', 1, 'for @Ana Souza and @ana', { person: bia })
    w.conversations[0].last = { person: bia, mine: false, text: said.text, at: said.at }
    const item: ActivityItem = {
      kind: 'mention',
      message: said,
      title: 'general',
      conversation_kind: 'open',
      people: [bia],
      at: said.at,
      new: true,
      own_thread: false,
      word: null,
      emoji: [],
    }
    const { host } = await open(w, {}, { 'activity::list': () => ({ items: [item], new: 0, next: null }) })
    const all = 'for @Ana Souza and @Ana Souza'
    const list = host.items('conversations') as { key: string; subtitle: string }[]
    expect(list.find((r) => r.key === 'general')?.subtitle).toBe(`Bia: ${all}`)
    await host.press('view-activity')
    await host.tick(20)
    expect((host.items('activity') as { title: string }[]).map((r) => r.title)).toContain(all)
  })
})

describe('who wrote', () => {
  test('is on their page after a press on the face or the name; the name, held, has the menu', async () => {
    const w = team()
    w.messages = [message('m', 1, 'hello', { person: bia })]
    const { host } = await into(w)
    for (const place of ['face', 'author']) {
      await host.itemPress('messages', 'm', place)
      await host.tick(20)
      expect(host.prop('person', 'title')).toBe('Bia Ramos')
      await host.back()
      await host.tick(20)
    }
    await host.itemLongPress('messages', 'm', 'author')
    await host.tick(20)
    expect(host.prop('menu-sheet', 'open')).toBe(true)
  })
})

describe('over a direct message', () => {
  test('stands how the other one is, and a press on them leads to their page', async () => {
    const w = team()
    w.people[1] = person(bia, { active_now: true, status: { emoji: '🎧', text: 'Listening', until: null } })
    const { host, say } = await into(w, 'dm')
    const head = () => [host.prop('conversation', 'subtitle'), host.prop('header-face', 'status') ?? null]
    expect(head()).toEqual(['Active · 🎧 Listening', 'ok'])
    await say({ type: 'people', people: [person(bia)] })
    expect(head()).toEqual(['Away', null])
    // Without the server nobody knows.
    w.people[1] = person(bia, { active_now: true })
    await say({ type: 'status', status: { ...w.status, online: false } })
    expect(head()).toEqual(['Offline', null])
    await host.press('header-face')
    await host.tick(20)
    expect(host.prop('person', 'title')).toBe('Bia Ramos')
  })

  test('is only that it is encrypted when the server knows nothing of people', async () => {
    const w = team()
    w.status = { ...w.status, can: { ...w.status.can, people: false } }
    const { host } = await into(w, 'dm')
    expect(host.prop('conversation', 'subtitle')).toBe('Encrypted')
  })
})

test('beside the name of a channel a press opens its details', async () => {
  const { host } = await into(team())
  await host.press('header-face')
  await host.tick(20)
  expect(host.prop('details', 'subtitle')).toBe('#general')
})
