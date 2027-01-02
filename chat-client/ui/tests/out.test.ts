import { expect, it } from 'vitest'
import type { ChatEvent, Conversation } from '../src/api'
import { Leaving, takenOut } from '../src/out'

const c = (id: string, more: Partial<Conversation> = {}) =>
  ({ id, kind: 'open', member: true, ...more }) as Conversation
const left = (id: string, mine = true) =>
  ({ type: 'messages', conversation: id, messages: [{ mine, happened: 'left' }], gone: [] }) as unknown as ChatEvent
const nobody = new Leaving()
const ids = (all: readonly Conversation[]) => all.map((x) => x.id)

it('tells of a private channel that is not in the list any more, and of an open one they are not in', () => {
  const before = [c('general'), c('pay', { kind: 'private' }), c('launch')]
  const now = [c('general'), c('launch', { member: false })]
  expect(ids(takenOut([], before, now, nobody))).toEqual(['pay', 'launch'])
})

it('says nothing of what they were not in, nor of messages between people', () => {
  const before = [c('launch', { member: false }), c('ana', { kind: 'direct' })]
  expect(takenOut([], before, [], nobody)).toEqual([])
})

it('says nothing to who left by themselves', () => {
  const leaving = new Leaving()
  leaving.hear(left('pay'), 1_000)
  leaving.hear(left('launch', false), 1_000)
  const at = { is: (id: string) => leaving.is(id, 2_000) }
  expect(ids(takenOut([], [c('pay'), c('launch')], [], at))).toEqual(['launch'])
})

it('tells who left, came back, and was taken out later', () => {
  const leaving = new Leaving()
  leaving.hear(left('pay'), 1_000)
  expect(leaving.is('pay', 60_000)).toBe(false)
})

it('goes on telling until they are in it again', () => {
  const out = [c('pay')]
  expect(takenOut(out, [c('general')], [c('general')], nobody)).toBe(out)
  expect(takenOut(out, [c('general')], [c('general'), c('pay')], nobody)).toEqual([])
})
