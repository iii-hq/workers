import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  forgetChat,
  forgetEdit,
  type KeptMessage,
  keepEdit,
  keepMessage,
  noteEdit,
  type OutboxStore,
  setOutboxStoreForTests,
  takeOverEdits,
  takeOverMessages,
} from './outbox'

const rows = new Map<string, KeptMessage>()
const store: OutboxStore = {
  all: async () => [...rows.values()],
  put: async (message) => void rows.set(message.id, message),
  patch: async (id, change) => {
    const row = rows.get(id)
    if (row) rows.set(id, { ...row, ...change })
  },
  remove: async (id) => void rows.delete(id),
  claim: async (id, from, to) => {
    const row = rows.get(id)
    if (row?.tab !== from) return false
    rows.set(id, { ...row, tab: to })
    return true
  },
}
const settled = () => new Promise((resolve) => setTimeout(resolve, 0))
const plums = {
  id: 'e_1',
  conversationId: 's-1',
  text: 'And the plums',
  attachments: [],
}
/** As a page that is gone left it. */
const left = (change: Partial<KeptMessage>): KeptMessage => ({
  ...plums,
  state: 'preparing',
  tab: 'gone',
  at: Date.now(),
  ...change,
})

const quick = new Map<string, string>()
beforeEach(() => {
  rows.clear()
  quick.clear()
  vi.stubGlobal(
    'localStorage',
    new Proxy(
      {
        setItem: (key: string, value: string) => void quick.set(key, value),
        getItem: (key: string) => quick.get(key) ?? null,
        removeItem: (key: string) => void quick.delete(key),
      },
      {
        ownKeys: () => [...quick.keys()],
        getOwnPropertyDescriptor: () => ({
          enumerable: true,
          configurable: true,
        }),
      },
    ),
  )
  setOutboxStoreForTests(store)
})
afterEach(() => {
  setOutboxStoreForTests(null)
  vi.unstubAllGlobals()
})

it('keeps a message until the harness has it, and says whether it was asked', async () => {
  const plan = { id: 'a', name: 'plan.pdf', size: 3, type: 'application/pdf' }
  const kept = keepMessage({ ...plums, attachments: [plan] })
  await settled()
  expect(rows.get('e_1')).toMatchObject({
    text: plums.text,
    state: 'preparing',
  })
  await kept.out()
  expect(rows.get('e_1')?.state).toBe('out')
  kept.done()
  // Late steps bring nothing back.
  kept.inDraft()
  void kept.out()
  await settled()
  expect(rows.size).toBe(0)
})

it('holds up no send without files', async () => {
  const kept = keepMessage(plums)
  expect(kept.out()).toBeNull()
  await settled()
  expect(rows.get('e_1')?.state).toBe('out')
})

it('hands over what a page that is gone left in this chat, once and in order', async () => {
  rows.set('e_2', left({ id: 'e_2', at: Date.now() - 5 }))
  rows.set('e_1', left({ at: Date.now() - 9 }))
  rows.set('e_3', left({ id: 'e_3', conversationId: 's-2' }))
  const taken = await takeOverMessages('s-1')
  expect(taken.map((message) => message.id)).toEqual(['e_1', 'e_2'])
  expect(await takeOverMessages('s-1')).toEqual([])
  await taken[0].done()
  expect([...rows.keys()].sort()).toEqual(['e_2', 'e_3'])
})

it('leaves what this page still sends alone', async () => {
  keepMessage(plums)
  await settled()
  expect(await takeOverMessages('s-1')).toEqual([])
})

it('finds the first message of a chat that never got its session', async () => {
  rows.set('e_1', left({ conversationId: 'never', newChat: true }))
  expect(await takeOverMessages('other')).toEqual([])
  const isThere = (id: string) => id === 'never'
  expect(await takeOverMessages('another', true, isThere)).toEqual([])
  const taken = await takeOverMessages('another', true)
  expect(taken.map((message) => message.text)).toEqual(['And the plums'])
})

it('forgets a chat that is deleted, and no other', async () => {
  rows.set('e_1', left({}))
  rows.set('e_2', left({ id: 'e_2', conversationId: 's-2' }))
  await forgetChat('s-1')
  expect([...rows.keys()]).toEqual(['e_2'])
})

it('forgets what nobody came back for in a month', async () => {
  rows.set('e_1', left({ at: Date.now() - 31 * 24 * 60 * 60 * 1000 }))
  expect(await takeOverMessages('s-1')).toEqual([])
  expect(rows.size).toBe(0)
})

it('keeps the last words of an edit, apart from what was sent', async () => {
  keepEdit('s-1', 'e_9', { text: 'And the pl', attachments: [] })
  keepEdit('s-1', 'e_9', { text: 'And the pears', attachments: [] })
  await settled()
  expect(rows.size).toBe(1)
  // The page went away.
  for (const [id, row] of rows) rows.set(id, { ...row, tab: 'gone' })
  expect(await takeOverMessages('s-1')).toEqual([])
  const [edit] = await takeOverEdits('s-1')
  expect(edit).toMatchObject({ editOf: 'e_9', text: 'And the pears' })
  // Opened again, and given up: only what this tab keeps goes.
  rows.set('elsewhere', left({ id: 'elsewhere', editOf: 'e_9' }))
  forgetEdit('e_9')
  await edit.done()
  await settled()
  expect([...rows.keys()]).toEqual(['elsewhere'])
})

// Prevents: a first message that no chat takes, because the page went away between the
// session and the note of it.
it('a chat takes its own message, also when it still counts as new', async () => {
  rows.set('e_1', left({ newChat: true }))
  expect(await takeOverMessages('s-1')).toHaveLength(1)
})

// Prevents: words that are nowhere because the page went away in the moment of the send,
// before the database had them.
it('has the words at once, until the database has the message', async () => {
  const plan = { id: 'a', name: 'plan.pdf', size: 3, type: 'application/pdf' }
  const kept = keepMessage({ ...plums, attachments: [plan] })
  expect(quick.size).toBe(1)
  const [[key, words]] = quick
  await settled()
  expect(quick.size).toBe(0)
  kept.done()
  await settled()
  // As a page that is gone left them.
  quick.set(key, words.replace(/"tab":"[^"]*"/, '"tab":"gone"'))
  const [message] = await takeOverMessages('s-1')
  expect(message).toMatchObject({
    text: 'And the plums',
    attachments: [],
    lostFiles: [{ name: 'plan.pdf', size: 3 }],
    state: 'preparing',
  })
  expect(quick.size).toBe(0)
  await message.done()
  expect(await takeOverMessages('s-1')).toEqual([])
})

// Prevents: "not sent" said of a message that had gone out while its files were still being
// written down.
it('what is written at once hears of each step, and goes with its chat', async () => {
  const plan = { id: 'a', name: 'plan.pdf', size: 3, type: 'application/pdf' }
  const kept = keepMessage({ ...plums, attachments: [plan], newChat: true })
  kept.hasSession()
  void kept.out()
  const [words] = quick.values()
  expect(JSON.parse(words)).toMatchObject({ state: 'out', newChat: false })
  await forgetChat('s-1')
  expect(quick.size).toBe(0)
  // Nothing brings it back.
  kept.inDraft()
  expect(quick.size).toBe(0)
})

it('brings a message to where it was when the page went away', async () => {
  const plan = { id: 'a', name: 'plan.pdf', size: 3, type: 'application/pdf' }
  rows.set('e_1', left({ attachments: [plan], newChat: true }))
  const quickly = left({ state: 'out', newChat: false })
  quick.set('iii-console-outbox:e_1', JSON.stringify(quickly))
  const [message] = await takeOverMessages('s-1')
  expect(message).toMatchObject({ state: 'out', attachments: [plan] })
  expect(quick.size).toBe(0)
})

// Prevents: a message still being stored offered again, because the page went between its
// copy and the note that it was out.
it('keeps the words written at once until the database knows how far it came', async () => {
  const plan = { id: 'a', name: 'plan.pdf', size: 3, type: 'application/pdf' }
  const waiting: (() => void)[] = []
  const slowly = () => new Promise<void>((resolve) => waiting.push(resolve))
  setOutboxStoreForTests({
    ...store,
    put: (message) => slowly().then(() => store.put(message)),
    patch: (id, change) => slowly().then(() => store.patch(id, change)),
  })
  const kept = keepMessage({ ...plums, attachments: [plan] })
  await settled()
  void kept.out()
  waiting.shift()?.()
  await settled()
  expect(rows.get('e_1')?.state).toBe('preparing')
  expect([...quick.values()].join()).toContain('"state":"out"')
  waiting.shift()?.()
  await settled()
  expect(rows.get('e_1')?.state).toBe('out')
  expect(quick.size).toBe(0)
})

// Prevents: "not sent" said of a message that may have gone out, because the database had
// it already and hung when that was to be noted.
it('that it goes out is written at once, also when the database had it', async () => {
  const plan = { id: 'a', name: 'plan.pdf', size: 3, type: 'application/pdf' }
  setOutboxStoreForTests({ ...store, patch: () => new Promise(() => {}) })
  const kept = keepMessage({ ...plums, attachments: [plan] })
  await settled()
  expect(quick.size).toBe(0)
  void kept.out()
  expect([...quick.values()].join()).toContain('"state":"out"')
})

// Prevents: what was typed right before a reload gone from the edit of a queued message.
it('has the words of an edit as they are typed', async () => {
  keepEdit('s-1', 'e_9', { text: 'And the pl', attachments: [] })
  await settled()
  expect(quick.size).toBe(0)
  noteEdit('s-1', 'e_9', { text: 'And the plums', attachments: [] })
  // The page went away.
  for (const [id, row] of rows) rows.set(id, { ...row, tab: 'gone' })
  for (const [key, words] of quick)
    quick.set(key, words.replace(/"tab":"[^"]*"/, '"tab":"gone"'))
  const [edit] = await takeOverEdits('s-1')
  expect(edit).toMatchObject({ editOf: 'e_9', text: 'And the plums' })
  expect(quick.size).toBe(0)
  noteEdit('s-1', 'e_9', { text: 'And', attachments: [] })
  forgetEdit('e_9')
  expect(quick.size).toBe(0)
})
