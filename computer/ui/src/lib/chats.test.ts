// Run: node --test src/lib/chats.test.ts (Node >= 23.6 strips types).
import assert from 'node:assert/strict'
import { it } from 'node:test'
import { askParents, belongsTo, chatParents, subscribeChats } from './chats.ts'

const sessions: Record<string, Record<string, unknown> | undefined> = {
  helper: { parent_session_id: 'middle' },
  middle: { side_chat_of: 'main' },
  main: {},
  round: { parent_session_id: 'trip' },
  trip: { parent_session_id: 'round' },
}
const calls: string[] = []
let fails = false
const iii = {
  call: async (_: string, { session_id: id }: { session_id: string }) => {
    calls.push(id)
    if (fails) throw new Error('away')
    return sessions[id] ? { meta: { metadata: sessions[id] } } : null
  },
} as unknown as Parameters<typeof askParents>[0]

it("shows a picture in its own chat and in the one that started the helper, in no other's", async () => {
  assert.equal(belongsTo('helper', 'main', chatParents()), false, 'not known yet: its own only')
  let told = 0
  const off = subscribeChats(() => told++)
  await Promise.all([askParents(iii, 'helper'), askParents(iii, 'helper')])
  off()
  assert.equal(told, 1)
  assert.deepEqual(calls, ['helper', 'middle', 'main'])
  for (const chat of ['helper', 'middle', 'main']) assert.ok(belongsTo('helper', chat, chatParents()), chat)
  assert.equal(belongsTo('helper', 'another', chatParents()), false)
  assert.equal(belongsTo('main', 'helper', chatParents()), false, "a chat's own picture isn't its helper's")
})

it('shows one that no chat drives everywhere, and all of them while no chat is open', () => {
  assert.ok(belongsTo(undefined, 'main', new Map()))
  assert.ok(belongsTo('other', null, new Map()))
})

it('ends on a circle and on a deleted chat, and asks again after a failure', async () => {
  await askParents(iii, 'round')
  assert.deepEqual(chatParents().get('round'), ['trip'])
  fails = true
  await askParents(iii, 'gone')
  assert.equal(chatParents().has('gone'), false)
  fails = false
  await askParents(iii, 'gone')
  assert.deepEqual(chatParents().get('gone'), [])
})
