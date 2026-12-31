import { expect, it } from 'vitest'
import type { TeamEmoji } from '../src/api'
import { emojiName, emojiNamed, findTeamEmoji, withEmoji } from '../src/emoji'

it('knows the names people type', () => {
  const of = (names: string) => names.split(' ').map(emojiNamed).join(' ')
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
