import assert from 'node:assert/strict'
import { test } from 'node:test'
import { sendInChat } from '../../packages/console-ui/chat.mjs'
import { sendPrompt } from '../ui/src/send-prompt.ts'

const TEXT = 'Remove the onboarding worker from this project.'

/**
 * A console with these stored chats (their metadata by id). `open`: the chats
 * with a message box; selecting a stored one opens it, unless it is archived.
 */
function consoleWith(stored = {}, open = []) {
  const did = { started: [], sent: [], selected: [] }
  const chat = {
    startChat: async (request) => {
      const id = `new-${did.started.push(request)}`
      stored[id] = {}
      return id
    },
    selectConversation: (id) => {
      did.selected.push(id)
      if (stored[id] && !stored[id].archived_at) open.push(id)
    },
    compose: ({ sessionId, text, submit }) => {
      if (!open.includes(sessionId)) return 'unavailable'
      did.sent.push({ sessionId, text, submit })
      return 'composed'
    },
  }
  const iii = {
    call: async (_id, { session_id }) => (stored[session_id] ? { meta: { metadata: stored[session_id] } } : null),
  }
  return { host: { chat, iii }, did }
}
const send = (host, chat, prompt = { text: TEXT }) => sendPrompt(host, prompt, { chat, agent: 'tour' }, sendInChat)
const inTourChat = [{ sessionId: 'tour-chat', text: TEXT, submit: true }]

for (const [name, stored, open] of [
  ['open', { 'tour-chat': {} }, ['tour-chat']],
  ['open and not stored yet', {}, ['tour-chat']],
  ['closed, with another one on screen', { 'tour-chat': {}, other: {} }, ['other']],
]) {
  test(`the tour's chat is ${name}: the prompt is sent there, once`, async () => {
    const { host, did } = consoleWith(stored, open)
    assert.equal(await send(host, 'tour-chat'), 'tour-chat')
    assert.deepEqual(did, { started: [], sent: inTourChat, selected: ['tour-chat'] })
  })
}

for (const [name, chat, stored] of [
  ['was deleted', 'tour-chat', { other: {} }],
  ['was archived', 'tour-chat', { 'tour-chat': { archived_at: 5 }, other: {} }],
  ['never was', null, { other: {} }],
]) {
  test(`the tour's chat ${name}: the prompt starts a new one, and no other chat gets it`, async () => {
    const { host, did } = consoleWith(stored, ['other'])
    assert.equal(await send(host, chat), 'new-1')
    assert.deepEqual(did, { started: [{ text: TEXT, agent: 'tour' }], sent: [], selected: ['new-1'] })
  })
}

test('a chat that does not open: nothing is sent, and the answer says so', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const { host, did } = consoleWith({ 'tour-chat': {} })
  host.chat.selectConversation = () => {}
  let answer
  const sending = send(host, 'tour-chat').then((id) => {
    answer = id
  })
  while (answer === undefined) {
    t.mock.timers.tick(100)
    await new Promise((resolve) => setImmediate(resolve))
  }
  await sending
  assert.equal(answer, null)
  assert.deepEqual([did.started, did.sent], [[], []])
})

test('a prompt with a profile of its own starts a chat under it', async () => {
  const { host, did } = consoleWith({ 'tour-chat': {} }, ['tour-chat'])
  assert.equal(await send(host, 'tour-chat', { text: 'hey', agent: 'guide' }), 'new-1')
  assert.deepEqual(did.started, [{ text: 'hey', agent: 'guide' }])
  assert.deepEqual(did.sent, [])
})

test('a console that cannot start a chat says so', async () => {
  const { host } = consoleWith()
  delete host.chat.startChat
  await assert.rejects(send(host, null), /too old/)
})
