import { expect, it } from 'vitest'
import type { TeamEmoji } from '../src/api'
import {
  asEmojiName,
  completeEmoji,
  emojiName,
  emojiNamed,
  FEW,
  findEmoji,
  findTeamEmoji,
  knowing,
  labelOf,
  withEmoji,
} from '../src/emoji'
import { SOME } from './some-emoji'

const known = knowing(SOME)
const completed = (written: string, team: string[] = [], from = known) =>
  completeEmoji(
    written,
    team.map((name) => ({ name }) as TeamEmoji),
    from,
    8,
  ).map((found) => found.name)
const found = (query: string) => findEmoji(query, known).map((e) => e.names[0])

it('knows the names people type', () => {
  const of = (names: string) =>
    names
      .split(' ')
      .map((name) => emojiNamed(name))
      .join(' ')
  expect(of('+1 -1 thumbsup smile heart tada fire rocket eyes')).toBe('👍 👎 👍 😄 ❤️ 🎉 🔥 🚀 👀')
  expect(emojiNamed('nothing-like-it')).toBeUndefined()
})

it("finds the team's own by any part of the name, those that begin with it first", () => {
  const team = ['on_ship', 'ship_day', 'lgtm'].map((name) => ({ name }) as TeamEmoji)
  const found = (query: string) => findTeamEmoji(team, query).map((e) => e.name)
  expect(found('ship')).toEqual(['ship_day', 'on_ship'])
  expect(found('shipd')).toEqual(['ship_day'])
  expect(found(':LG')).toEqual(['lgtm'])
  expect(found('x')).toEqual([])
  expect(found('')).toHaveLength(3)
})

it('makes a name of the name of a file', () => {
  const of = ['Ship Day (1).png', 'ação.GIF', 'a.b.webp', '___.png', `${'x'.repeat(40)}.png`].map(emojiName)
  expect(of).toEqual(['ship_day_1', 'acao', 'a_b', '', 'x'.repeat(32)])
})

it('puts the emoji for the names in a command, and leaves those of the team', () => {
  const team = [{ name: 'rocket' }] as TeamEmoji[]
  expect(withEmoji('/status :palm_tree: away 10:30:20', team)).toBe('/status 🌴 away 10:30:20')
  expect(withEmoji('/status :rocket: :nothing_like_it:', team)).toBe('/status :rocket: :nothing_like_it:')
})

it('completes the name that is written, the usual ones before the rare', () => {
  const names = 'white_check_mark thinking 100 raised_h x ok_hand heart_eyes headphones dart rocket bus -1'
  expect(names.split(' ').map((name) => completed(name)[0])).toEqual(
    'white_check_mark thinking 100 raised_hands x ok_hand heart_eyes headphones dart rocket bus -1'.split(' '),
  )
  // Those that begin with it; a ship in a word of another comes after them.
  const ship = completed('sh')
  expect(ship[0]).toBe('shrug')
  expect(ship.indexOf('ship')).toBeLessThan(ship.indexOf('rocket'))
  expect(completed('hi')).toEqual([])
  expect(completed('man-shr')).toEqual(['man_shrugging'])
})

it('completes with the usual ones until all have come, and never after one letter but for x', () => {
  expect(completed('white_check_mark', [], FEW)).toEqual(['white_check_mark'])
  expect(completed('raised_h', [], FEW)[0]).toBe('raised_hands')
  expect(completed('r')).toEqual([])
  expect(completed('x')).toEqual(['x'])
})

it('has the exact name before one of the team that begins with it', () => {
  expect(completed('ship', ['ship_day']).slice(0, 2)).toEqual(['ship', 'ship_day'])
  expect(completed('rock', ['rocks'])).toEqual(['rocks', 'rocket'])
})

it('finds by names, label and other words, the beginning of a word before the middle of one', () => {
  // The other words of the usual ones are kept: the worker knows no "yes".
  expect(found('yes').slice(0, 2)).toEqual(['+1', 'white_check_mark'])
  expect(found('ship')[0]).toBe('ship')
  expect(found('thumbs up')[0]).toBe('+1')
  expect(found('hand ok')).toEqual(['ok_hand'])
  const bus = found('bus')
  expect(bus.indexOf('bus')).toBeLessThan(bus.indexOf('trolleybus'))
  expect(found('nothing like it')).toEqual([])
})

it('keeps every emoji in its group, after those that are used often', () => {
  expect(known.groups.map((g) => g.name)).toEqual(['Often used', ...SOME.map((g) => g.name)])
  expect(known.groups[0].emoji[0].emoji).toBe('👍')
  expect(known.all).toHaveLength(SOME.flatMap((g) => g.emoji).length)
})

it('says what an emoji is, not the words that find it', () => {
  expect(labelOf('👍', known)).toBe('thumbs up')
  expect(labelOf('👍', FEW)).toBe('thumbs up')
  expect(labelOf('🫎', known)).toBe('🫎')
  expect(labelOf(':capivara:', known)).toBe('capivara')
})

it('takes the accents from a name that is typed', () => {
  expect(['Coração', 'Ship Day', ':lgtm:', 'a  b'].map(asEmojiName)).toEqual(['coracao', 'ship_day', 'lgtm', 'a_b'])
})
