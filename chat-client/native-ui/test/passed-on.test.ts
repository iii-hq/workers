/** Channels and their people, and messages that are passed on. */
import { expect, test } from 'vitest'
import { message, open, person, pick, world } from './fake'

type Host = Awaited<ReturnType<typeof open>>['host']
const bia = { name: 'bia', display_name: 'Bia Ramos' }
const into = async (host: Host, id = 'general') => {
  await host.itemPress('conversations', id)
  await host.tick(20)
}
const press = async (host: Host, tag: string) => {
  await host.press(tag)
  await host.tick(20)
}

test('a direct message tells of everything by default', async () => {
  const { host } = await open(world())
  await host.mount('details', { conversation: 'dm' })
  await host.tick(20)
  expect(host.prop('level-default', 'title')).toBe('Default (All new messages)')
})

test('what was passed on out of a direct message does not name its person twice', async () => {
  const w = world()
  const from = {
    note: '',
    text: 'words',
    conversation: 'dm',
    message: 'x',
    person: bia,
    at: 1,
    can_open: true,
    deleted: false,
  }
  w.messages = [
    message('a', 1, 'words', { forward: { ...from, title: 'Bia Ramos' } }),
    message('b', 2, 'words', { forward: { ...from, title: '#general' } }),
  ]
  const { host } = await open(w)
  await into(host)
  const cards = (host.items('messages') as { passed?: { on: boolean; name: string; from: string } }[]).filter(
    (r) => r.passed?.on,
  )
  expect(cards.map(({ passed }) => `${passed?.name} ${passed?.from}`)).toEqual([
    'Bia Ramos in a direct message',
    'Bia Ramos from #general',
  ])
})

test('people are added to a channel from its details, by who may', async () => {
  const w = world()
  w.people.push(person({ name: 'caio', display_name: 'Caio Lima' }))
  const { host, did } = await open(w, {}, { 'conversation::add': () => ({ ok: true }) })
  await host.mount('details', { conversation: 'general', tab: 'people' })
  await host.tick(20)
  await press(host, 'add-to')
  expect(host.findAll('person-bia')).toHaveLength(0)
  await press(host, 'person-caio')
  await press(host, 'add')
  expect(did('conversation::add')).toEqual([{ conversation: 'general', people: ['caio'] }])
  expect(host.findAll('add-people')).toHaveLength(0)
})

test('nobody is added to a direct message, or to a channel that one is not in', async () => {
  for (const id of ['news', 'dm']) {
    const { host } = await open(world())
    await host.mount('details', { conversation: id, tab: 'people' })
    await host.tick(20)
    expect(host.findAll('add-to')).toHaveLength(0)
  }
})

test('a message is passed on: those chosen stand first, and it says where it went', async () => {
  const w = world()
  const { host } = await open(w, { actionMenu: pick('Forward…', 'Forward…'), toast: () => true })
  const forward = async (...to: string[]) => {
    await host.itemPress('messages', 'b', 'menu')
    await host.tick(20)
    for (const one of to) await press(host, `to-${one}`)
    const order = host.findAll({ type: 'ListRow' }).map((r) => String(r.props?.testTag))
    const first = order.filter((tag) => tag.startsWith('to-')).slice(0, to.length)
    await press(host, 'forward-send')
    return [first, host.toasts.at(-1)?.text]
  }
  await into(host)
  expect(await forward('dm', 'secret')).toEqual([['to-dm', 'to-secret'], 'Forwarded to #secret and Bia'])
  expect(await forward('dm')).toEqual([['to-dm'], 'Forwarded to Bia'])
  // Open leads there.
  expect(host.prop('conversation', 'title')).toBe('Bia')
})
