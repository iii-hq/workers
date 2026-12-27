import { expect, test } from 'vitest'
import { messageOf } from '../src/message.ts'
import { Place } from './support.ts'

const picture = (mimeType: string, data = 'QUJD') => ({ type: 'image' as const, mimeType, data })
const text = (text: string) => ({ type: 'text' as const, text })

test('pictures go with the text of a message', async () => {
  const place = new Place()
  const running = place.start()
  const sessionId = await running.ready()
  // More than the 32 MB the ACP library takes in one line by itself.
  const large = 'A'.repeat(15 * 1024 * 1024 * (4 / 3))
  const prompt = [text('Look'), picture('IMAGE/JPEG'), picture('image/png', large), picture('image/png', large)]
  expect((await running.ask('session/prompt', { sessionId, prompt })).result).toEqual({ stopReason: 'end_turn' })
  const sent = { data: large.length, mimeType: 'image/png' }
  const images = [{ data: 4, mimeType: 'image/jpeg' }, sent, sent]
  expect(place.calls('send')[0]!.message).toEqual({ text: 'Look', images })
}, 20_000)

test('a message with a picture Cursor does not take is refused before anything is sent', async () => {
  const place = new Place()
  const running = place.start()
  const sessionId = await running.ready()
  const answer = await running.ask('session/prompt', { sessionId, prompt: [text('Look'), picture('image/heic')] })
  const message = 'Cursor takes PNG, JPEG, GIF and WebP pictures, not image/heic.'
  expect(answer.error).toEqual({ code: -32602, message })
  expect(place.calls('send')).toEqual([])
  expect((await running.prompt(sessionId)).result).toEqual({ stopReason: 'end_turn' })
})

test('size and number of pictures have the limits Cursor documents', () => {
  const large = picture('image/png', 'A'.repeat(15 * 1024 * 1024 * (4 / 3) + 4))
  expect(() => messageOf([large])).toThrow('up to 15 MB')
  expect(() => messageOf(Array(6).fill(picture('image/gif')))).toThrow(
    'up to 5 pictures in one message, and this one has 6',
  )
  expect(messageOf([picture('image/webp')])).toEqual({ text: '', images: [{ data: 'QUJD', mimeType: 'image/webp' }] })
  expect(messageOf([text('a'), text('b')])).toBe('a\nb')
})
