/** Every emoji there is: the worker has them, and the app asks when somebody looks for one. */
import { describe, expect, test } from 'vitest'
import { open, person, pick, teamEmoji, world } from './fake'

type Host = Awaited<ReturnType<typeof open>>['host']
const one = (emoji: string, names: string, label: string) => ({ emoji, names: names.split(' '), label })
const smileys = ['😀', '😃', '😄', '😁', '😆', '😅', '🤣', '😂', '🙂'].map((e, i) => one(e, `smiley_${i}`, `face ${i}`))
const ALL = {
  groups: [
    { name: 'Smileys', emoji: [...smileys, one('🤔', 'thinking thinking_face', 'thinking face')] },
    { name: 'People', emoji: [one('👍', 'thumbsup +1', 'thumbs up'), one('🤷', 'shrug', 'person shrugging')] },
    {
      name: 'Travel',
      emoji: [one('🚌', 'bus', 'bus'), one('🚢', 'ship', 'ship'), one('🏢', 'office', 'office building')],
    },
    { name: 'Symbols', emoji: [one('❤️', 'heart', 'red heart'), one('💯', '100', 'hundred points')] },
  ],
}
const into = async (host: Host) => {
  await host.itemPress('conversations', 'general')
  await host.tick(20)
}
const press = async (host: Host, tag: string) => {
  await host.press(tag)
  await host.tick(20)
}
const type = async (host: Host, tag: string, text: string) => {
  await host.type(tag, text)
  await host.tick(20)
}
/** What stands in the rows of eight. */
const drawn = (host: Host) =>
  (host.items('all-emoji') as Record<string, string>[]).flatMap((r) =>
    Array.from({ length: 8 }, (_, i) => r[`e${i}`]).filter(Boolean),
  )
const react = async (host: Host) => {
  await host.itemPress('messages', 'b', 'menu')
  await host.tick(20)
}

describe('every emoji', () => {
  test('is there to react with: by group, and by what one calls it', async () => {
    const w = world()
    w.emoji = [teamEmoji('ship_day'), teamEmoji('capivara')]
    const { host, did } = await open(w, { actionMenu: pick('React', 'React') }, { 'emoji::all': () => ALL })
    await into(host)
    // They are many: nobody waits for them who does not look for one.
    expect(did('emoji::all')).toEqual([])
    await react(host)
    expect(did('emoji::all')).toEqual([{}])
    expect(host.findAll('react-👍')).toHaveLength(1)
    expect(drawn(host)).toEqual([...smileys.map((s) => s.emoji), '🤔'])
    await press(host, 'group-Travel')
    expect(drawn(host)).toEqual(['🚌', '🚢', '🏢'])

    // A name as it is, then what begins so, and what has it somewhere last.
    await type(host, 'find-emoji', 'ship')
    expect(drawn(host)).toEqual(['🚢'])
    expect(host.findAll('react-:ship_day:')).toHaveLength(1)
    expect(host.findAll('react-:capivara:')).toHaveLength(0)
    expect(host.findAll('react-👍')).toHaveLength(0)
    // What people call it, though it is not its name.
    await type(host, 'find-emoji', 'love')
    expect(drawn(host)).toEqual(['❤️'])
    await type(host, 'find-emoji', 'nothing like it')
    expect(host.prop('no-emoji', 'text')).toBe('No emoji for “nothing like it”')
    await type(host, 'find-emoji', 'bus')
    await host.itemPress('all-emoji', 'found 0', 'at-0')
    await host.tick(20)
    expect(did('message::react')).toEqual([{ message: 'b', emoji: '🚌', on: true }])
    expect(host.prop('reactions', 'open')).toBe(false)

    // Asked once, and it opens as if nothing had been looked for.
    await react(host)
    expect(did('emoji::all')).toHaveLength(1)
    expect(host.prop('find-emoji', 'value')).toBe('')
  })

  test('cannot be had: it says so, the usual ones stay, and it asks again', async () => {
    const w = world()
    w.failing['emoji::all'] = 'away'
    const { host } = await open(w, { actionMenu: pick('React') }, { 'emoji::all': () => ALL })
    await into(host)
    await react(host)
    expect(host.prop('emoji-missing', 'text')).toBe('The other emoji cannot be read now.')
    expect(host.findAll('react-👍')).toHaveLength(1)
    // The few that the app has are found all the same.
    await type(host, 'find-emoji', 'rocket')
    expect(drawn(host)).toEqual(['🚀'])
    await type(host, 'find-emoji', '')
    w.failing = {}
    await press(host, 'emoji-again')
    expect(host.findAll('emoji-missing')).toHaveLength(0)
    expect(drawn(host)).toContain('🤔')
  })

  test('goes into the field, and completes a name there', async () => {
    const w = world()
    w.emoji = [teamEmoji('ship_day')]
    const { host } = await open(w, { actionMenu: pick('Emoji') }, { 'emoji::all': () => ALL })
    await into(host)
    await press(host, 'plus')
    await press(host, 'group-Travel')
    await host.itemPress('all-emoji', 'Travel 0', 'at-1')
    await host.tick(20)
    expect(host.prop('message', 'value')).toBe('🚢 ')
    const chips = async (text: string) => {
      await type(host, 'message', text)
      return host
        .findAll({ type: 'Chip' })
        .filter((c) => String(c.props?.testTag).startsWith('choice-'))
        .map((c) => c.props?.text)
    }
    expect(await chips('at :bus')).toEqual(['🚌 bus'])
    expect(await chips('at :thinking')).toEqual(['🤔 thinking'])
    // Those of the team come first; a name that has it in the middle of a word is none.
    expect(await chips('at :sh')).toEqual([':ship_day:', '🤷 shrug', '🚢 ship'])
    await press(host, 'choice-🚢')
    expect(host.prop('message', 'value')).toBe('at 🚢 ')
  })

  test('is there for a status, too', async () => {
    const w = world()
    w.people = [person({ name: 'ana', display_name: 'Ana' }), person({ name: 'bia', display_name: 'Bia' })]
    const { host } = await open(w, { actionMenu: pick('Set a status…') }, { 'emoji::all': () => ALL })
    await press(host, 'me')
    await press(host, 'status-emoji')
    await type(host, 'find-emoji', 'bus')
    await host.itemPress('all-emoji', 'found 0', 'at-0')
    await host.tick(20)
    expect(host.prop('status-emoji', 'text')).toBe('🚌')
  })
})
