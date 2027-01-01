/** What the person says of themselves, what they want to be told of, and who is there. */
import { describe, expect, test } from 'vitest'
import { open, person, world } from './fake'

type Menu = { title?: string; subtitle?: string; actions: { label: string }[] }
/** Answers `actionMenu` with the actions of these names, and keeps what was offered. */
const menus = (...labels: string[]) => {
  const offered: { title?: string; subtitle?: string; labels: string[] }[] = []
  const actionMenu = (menu: Menu) => {
    offered.push({ title: menu.title, subtitle: menu.subtitle, labels: menu.actions.map((a) => a.label) })
    const label = labels.shift()
    return label === undefined ? -1 : menu.actions.findIndex((a) => a.label === label)
  }
  return { offered, ui: { actionMenu } }
}
/** Where the test's device is. */
const ZONE = 'UTC'
const bia = { name: 'bia', display_name: 'Bia Ramos' }

describe('me', () => {
  test('offers what there is, and what is the other way round', async () => {
    const w = world()
    const { offered, ui } = menus('Show me as away')
    const { host, did, say } = await open(w, ui)
    await host.press('me')
    await host.tick(20)
    expect(offered[0].labels).toEqual([
      'Set a status…',
      'Pause notifications…',
      'Show me as away',
      'Preferences',
      'Your machines',
      'Unread only',
      'Recent first',
      'By name',
    ])
    expect(did('prefs::set')).toEqual([{ away: true }])
    await say({
      type: 'people',
      people: [{ ...w.people[0], paused: true, status: { emoji: '🎯', text: 'Focus', until: null } }],
    })
    await host.press('me')
    await host.tick(20)
    expect(offered[1]).toMatchObject({ title: 'Ana', subtitle: '🎯 Focus' })
    expect(offered[1].labels.slice(1, 3)).toEqual(['Resume notifications', 'Show me as active'])
  })

  test('a server that knows nothing of people is asked for nothing of it', async () => {
    const w = world()
    w.status.can.people = false
    w.people = [person({ name: 'ana', display_name: 'Ana' }, { active_now: true })]
    const { offered, ui } = menus()
    const { host } = await open(w, ui)
    await host.press('me')
    await host.tick(20)
    expect(offered[0].labels.slice(0, 3)).toEqual(['Pause notifications…', 'Preferences', 'Your machines'])
    expect(offered[0].subtitle).toBeUndefined()
  })

  test('a pause begins with one press, and ends with one', async () => {
    const w = world()
    const { offered, ui } = menus('Pause notifications…', 'Resume notifications')
    const { host, did, say } = await open(w, ui)
    await host.press('me')
    await host.tick(20)
    await host.press('when 1 hour')
    await host.tick(20)
    expect(did('prefs::set')).toEqual([{ paused_until: 3_600 }])
    expect(host.prop('pause-sheet', 'open')).toBe(false)
    await say({ type: 'people', people: [{ ...w.people[0], paused: true }] })
    w.about.paused_until = '15:30'
    await host.press('me')
    await host.tick(20)
    expect(offered[1].subtitle).toBe('Paused · No notices until 15:30')
    expect(did('prefs::set').at(-1)).toEqual({ paused_until: 0 })
  })

  test('a status: a suggestion fills it in, and Save is what sets it', async () => {
    const { ui } = menus('Set a status…')
    const { host, did } = await open(world(), ui)
    await host.press('me')
    await host.tick(20)
    expect(host.prop('save-status', 'enabled')).toBe(false)
    expect(host.prop('clear-status', 'visible')).toBe(false)
    await host.press('suggest In a meeting')
    expect(host.prop('status-text', 'value')).toBe('In a meeting')
    expect(host.prop('when 1 hour', 'selected')).toBe(true)
    expect(did('person::set-status')).toEqual([])
    await host.press('status-emoji')
    await host.type('find-emoji', 'rocket')
    await host.tick(20)
    await host.itemPress('all-emoji', 'found 0', 'at-0')
    await host.tick(20)
    await host.press('save-status')
    await host.tick(20)
    expect(did('person::set-status')).toEqual([{ emoji: '🚀', text: 'In a meeting', until: 3_600 }])
    expect(host.prop('status-sheet', 'open')).toBe(false)
  })

  test('a status that ends at another time keeps it, and can be cleared', async () => {
    const w = world()
    w.people[0].status = { emoji: '🎯', text: 'Focus', until: 5_555 }
    w.about.status_until = '15:30'
    const { ui } = menus('Set a status…', 'Set a status…')
    const { host, did } = await open(w, ui)
    await host.press('me')
    await host.tick(20)
    expect(host.prop('when-other', 'text')).toBe('Until 15:30')
    await host.type('status-text', 'Focus on the release')
    await host.press('save-status')
    await host.tick(20)
    expect(did('person::set-status')).toEqual([{ emoji: '🎯', text: 'Focus on the release', until: 5_555 }])
    await host.press('me')
    await host.tick(20)
    await host.press('clear-status')
    await host.tick(20)
    expect(did('person::set-status').at(-1)).toEqual({ emoji: '', text: '' })
  })

  test('what was written of a status is there again after a time was picked', async () => {
    const { ui } = menus('Set a status…')
    const { host, did } = await open(world(), ui)
    await host.press('me')
    await host.tick(20)
    await host.type('status-text', 'Away')
    await host.press('when-pick')
    await host.tick(20)
    await host.press('when-choose')
    await host.tick(20)
    expect(host.prop('status-text', 'value')).toBe('Away')
    expect(host.prop('when-other', 'text')).toBe('Tomorrow at 9:00')
    await host.press('save-status')
    await host.tick(20)
    expect(did('person::set-status')).toEqual([{ emoji: '', text: 'Away', until: 9_000 }])
  })

  test('a status that the server did not take stays in the sheet', async () => {
    const w = world()
    w.failing['person::set-status'] = "The team's chat can't be reached now."
    const { ui } = menus('Set a status…')
    const { host } = await open(w, ui)
    await host.press('me')
    await host.tick(20)
    await host.press('suggest Sick')
    await host.press('save-status')
    await host.tick(20)
    expect(host.prop('status-sheet', 'open')).toBe(true)
    expect(host.prop('status-text', 'value')).toBe('Sick')
  })
})

describe('preferences', () => {
  const opened = async (w = world(), calls: Record<string, (p: any) => unknown> = {}) => {
    const all = await open(w, menus('Preferences').ui, calls)
    await all.host.press('me')
    await all.host.tick(20)
    return { w, ...all }
  }

  test('each is kept at once', async () => {
    const { host, did } = await opened()
    await host.press('level-nothing')
    await host.toggle('sound')
    await host.toggle('quiet')
    await host.tick(20)
    await host.press('day-6')
    await host.tick(20)
    const quiet = { days: [1, 2, 3, 4, 5], from: '19:00', to: '08:00', zone: ZONE }
    expect(did('prefs::set')).toEqual([
      { level: 'nothing' },
      { sound: false },
      { quiet: { ...quiet, off: false } },
      { quiet: { ...quiet, off: false, days: [1, 2, 3, 4, 5, 6] } },
    ])
    expect(host.prop('quiet-to', 'title')).toBe('To, the next day')
    await host.press('quiet-from')
    await host.tick(20)
    await host.pick('when-picker', '07:00')
    await host.press('when-choose')
    await host.tick(20)
    expect(did('prefs::set').at(-1)).toMatchObject({ quiet: { from: '07:00' } })
    expect(host.prop('quiet-to', 'title')).toBe('To')
  })

  test('what the server sees is said where it sees something', async () => {
    const { host } = await opened()
    expect(host.prop('server-sees', 'visible')).not.toBe(false)
    const w = world()
    w.status.can.people = false
    const old = await opened(w)
    expect(old.host.prop('server-sees', 'visible')).toBe(false)
  })

  test('who writes the words of a voice message down is named, and can be stopped', async () => {
    const w = world()
    w.status.can.voice = true
    let services = [{ service: 'elevenlabs', name: 'ElevenLabs' }]
    const calls = {
      'voice::agreed': () => ({ services }),
      'voice::forget': ({ service }: { service: string }) => {
        services = services.filter((s) => s.service !== service)
        return { ok: true }
      },
    }
    const { host, did } = await opened(w, calls)
    expect(host.prop('agreed-elevenlabs', 'text')).toBe('ElevenLabs writes the words of your voice messages down')
    w.failing['voice::forget'] = 'This could not be kept.'
    await host.press('stop-elevenlabs')
    await host.tick(20)
    expect([host.toasts.at(-1)?.text, host.findAll('agreed-elevenlabs').length]).toEqual(['This could not be kept.', 1])
    w.failing = {}
    await host.press('stop-elevenlabs')
    await host.tick(20)
    expect([did('voice::forget').at(-1), host.findAll('agreed-elevenlabs').length]).toEqual([
      { service: 'elevenlabs' },
      0,
    ])
    // Nobody was said yes to, and without voice nobody is asked for.
    expect((await opened(w, calls)).host.findAll('agreed-elevenlabs')).toEqual([])
    const old = await opened(world(), calls)
    expect(old.did('voice::agreed')).toEqual([])
  })

  test('one that could not be kept goes back', async () => {
    const { w, host } = await opened()
    w.failing['prefs::set'] = 'No.'
    await host.press('level-all')
    await host.tick(20)
    expect(host.prop('level-all', 'selected')).toBe(false)
    expect(host.prop('level-mentions', 'selected')).toBe(true)
  })

  test('keywords are kept when they are sent, and follow another machine', async () => {
    const { w, host, did, say } = await opened()
    await host.type('keywords', 'billing, , refund')
    expect(did('prefs::set')).toEqual([])
    await host.submit('keywords')
    await host.tick(20)
    expect(did('prefs::set')).toEqual([{ keywords: ['billing', 'refund'] }])
    w.prefs = { ...w.prefs, keywords: ['invoice'] }
    await say({ type: 'personal', keys: ['prefs'] })
    expect(host.prop('keywords', 'value')).toBe('invoice')
  })
})

describe('people', () => {
  test('who is active is put in place, and no list is read for it', async () => {
    const w = world()
    const { host, say } = await open(w)
    const [listed, peopled] = [w.listed, w.peopled]
    const here = () => (host.items('conversations').at(-1) as { active: unknown }).active !== null
    expect(here()).toBe(false)
    await say({
      type: 'people',
      people: [{ ...w.people[1], active_now: true }, person({ name: 'caio', display_name: 'Caio' })],
    })
    expect(here()).toBe(true)
    expect([w.listed, w.peopled]).toEqual([listed, peopled])
  })

  test('the app says that the person is here at most once a minute', async () => {
    const { host, did } = await open(world())
    expect(did('presence::set')).toEqual([{ zone: ZONE }])
    await host.itemPress('conversations', 'dm')
    await host.tick(20)
    await host.type('message', 'Hello')
    expect(did('presence::set')).toHaveLength(1)
    await host.tick(61_000)
    expect(did('presence::set')).toHaveLength(1)
    await host.type('message', 'Hello there')
    expect(did('presence::set')).toHaveLength(2)
  })

  test('a machine that waits to be let in says nothing', async () => {
    const w = world()
    w.status = { ...w.status, stage: 'new_machine', locked: 0 }
    const { did } = await open(w)
    expect(did('presence::set')).toEqual([])
  })

  test('over the field stands who takes no notices now', async () => {
    const w = world()
    w.people[1] = person(bia, { paused: true })
    const { host, say } = await open(w)
    await host.itemPress('conversations', 'dm')
    await host.tick(20)
    expect(host.prop('paused', 'text')).toBe('Bia has paused notifications.')
    await say({ type: 'people', people: [person(bia)] })
    expect(host.findAll('paused')).toHaveLength(0)
  })

  const page = async (w = world(), of = 'bia') => {
    const all = await open(w, menus('Details').ui)
    await all.host.itemPress('conversations', 'dm')
    await all.host.tick(20)
    await all.host.press('conversation-menu')
    await all.host.tick(20)
    await all.host.select('tabs', 1)
    await all.host.press(`member-${of}`)
    await all.host.tick(20)
    return all
  }

  test('their page says what is known of them', async () => {
    const w = world()
    const status = { emoji: '🎧', text: 'Listening', until: 5_555 }
    w.people[1] = person(bia, { active_now: true, title: 'Product designer', status, paused: true })
    w.about = { there: '14:20', status_until: '15:30', paused_until: 'tomorrow at 9:00' }
    const { host } = await page(w)
    expect(host.prop('person-title', 'text')).toBe('Product designer')
    expect(host.prop('person-standing', 'text')).toBe('@bia · Active')
    expect(host.prop('person-status', 'title')).toBe('🎧  Listening')
    expect(host.prop('person-status', 'subtitle')).toBe('Until 15:30')
    expect(host.prop('person-there', 'title')).toBe('14:20 there')
    expect(host.prop('person-paused', 'subtitle')).toBe('Until tomorrow at 9:00')
    // Only the channels that both are in: `news` is one Ana did not join.
    expect(host.findAll('common-general')).toHaveLength(1)
    expect(host.findAll('common-secret')).toHaveLength(1)
    expect(host.findAll('common-news')).toHaveLength(0)
  })

  test('without a title and without a server that knows, there is only their name', async () => {
    const w = world()
    w.status.can.people = false
    const { host } = await page(w)
    expect(host.prop('person-title', 'text')).toBe('@bia')
    expect(host.prop('person-standing', 'text')).toBeFalsy()
    for (const gone of ['person-status', 'person-there', 'person-paused']) expect(host.findAll(gone)).toHaveLength(0)
  })

  test('on one’s own page the title is changed', async () => {
    const { host, did } = await page(world(), 'ana')
    expect(host.findAll('see-safety')).toHaveLength(0)
    expect(host.findAll('common-general')).toHaveLength(0)
    await host.press('edit-title')
    await host.tick(20)
    expect(host.prop('save-title', 'enabled')).toBe(false)
    await host.type('own-title', ' Engineer ')
    await host.press('save-title')
    await host.tick(20)
    expect(did('person::set-profile')).toEqual([{ title: 'Engineer' }])
    expect(host.prop('title-sheet', 'open')).toBe(false)
  })
})
