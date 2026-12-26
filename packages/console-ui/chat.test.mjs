import assert from 'node:assert/strict'
import { test } from 'node:test'
import { sendInChat } from './chat.mjs'

const message = { sessionId: 'chat-1', text: 'Record what you have.' }

/** A console whose chat takes text once it was asked `opensAfter` times. */
function consoleWith(opensAfter) {
  const did = []
  return {
    did,
    selectConversation: (id) => did.push(['select', id]),
    compose: (draft) => {
      did.push(['compose', draft])
      return did.filter(([what]) => what === 'compose').length > opensAfter ? 'composed' : 'unavailable'
    },
  }
}

test('sends by name in a chat that is open, then shows it', async () => {
  const chat = consoleWith(0)
  assert.equal(await sendInChat(chat, message), true)
  assert.deepEqual(chat.did, [
    ['compose', { ...message, submit: true }],
    ['select', 'chat-1'],
  ])
})

test('asks again until the chat has opened, and hands over once', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const chat = consoleWith(3)
  const sent = sendInChat(chat, message)
  for (let i = 0; i < 10; i += 1) {
    await Promise.resolve()
    t.mock.timers.tick(100)
  }
  assert.equal(await sent, true)
  assert.equal(chat.did.length, 5)
})

test('a second click while the chat is opening sends nothing more', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const chat = consoleWith(3)
  const clicks = [sendInChat(chat, message), sendInChat(chat, message)]
  for (let i = 0; i < 20; i += 1) {
    await Promise.resolve()
    t.mock.timers.tick(100)
  }
  assert.deepEqual(await Promise.all(clicks), [true, true])
  assert.equal(chat.did.filter(([what]) => what === 'select').length, 1)
  assert.equal(chat.did.length, 5)
  // Once it is through, the person can ask again.
  assert.equal(await sendInChat(chat, message), true)
  assert.equal(chat.did.length, 7)
})

test('says so when the chat never opens, or there is none', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const sent = sendInChat(consoleWith(Number.POSITIVE_INFINITY), message)
  for (let i = 0; i < 60; i += 1) {
    await Promise.resolve()
    t.mock.timers.tick(100)
  }
  assert.equal(await sent, false)
  assert.equal(await sendInChat(undefined, message), false)
  assert.equal(await sendInChat({}, message), false)
})

test('an older console answers nothing: that is handed over', async () => {
  assert.equal(await sendInChat({ compose: () => undefined }, message), true)
})
