import { expect, it } from 'vitest'
import { emojiNamed } from '../src/emoji'

it('knows the names people type', () => {
  const of = (names: string) => names.split(' ').map(emojiNamed).join(' ')
  expect(of('+1 -1 thumbsup smile heart tada fire rocket eyes')).toBe('👍 👎 👍 😄 ❤️ 🎉 🔥 🚀 👀')
  expect(emojiNamed('nothing-like-it')).toBeUndefined()
})
