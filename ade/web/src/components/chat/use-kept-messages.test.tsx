// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { KeptMessage, Left } from '@/lib/outbox'
import type { Attachment } from '@/types/chat'
import {
  type KeptEditOptions,
  type KeptMessagesOptions,
  useKeptEdit,
  useKeptMessages,
} from './use-kept-messages'

const left = vi.hoisted(() => ({
  messages: [] as Left[],
  edits: [] as Left[],
}))
vi.mock('@/lib/outbox', () => ({
  takeOverMessages: async () => left.messages.splice(0),
  takeOverEdits: async () => left.edits.splice(0),
  hasKeptEdits: async () => left.edits.length > 0,
}))

const steps: string[] = []
/** How edits that go to the draft are marked for the next reload. */
const marked: string[] = []
let draft = { text: '', attachments: [] as Attachment[] }
const hasMessage = vi.fn()
let saves = true
const options: KeptMessagesOptions = {
  conversationId: 's-1',
  isNew: false,
  isThere: () => false,
  hasMessage,
  draft: () => draft,
  putBack: (_id, copy) => {
    steps.push(`back: ${copy.text}|${copy.attachments.map((a) => a.id)}`)
  },
  clearDraft: () => steps.push('cleared'),
  saveDraft: async () => {
    steps.push(saves ? 'saved' : 'not saved')
    return saves
  },
  tell: (_id, _copy, unsure, lost) =>
    steps.push([unsure ? 'may be sent' : 'not sent', ...lost].join(': ')),
}
const plan = { id: 'local', name: 'plan.pdf', size: 3, type: 'application/pdf' }
const message = (
  state: KeptMessage['state'],
  attachments: Attachment[] = [],
) => ({
  id: 'e_1',
  conversationId: 's-1',
  text: 'And the plums',
  attachments,
  state,
  tab: 'gone',
  at: 1,
  done: async () => void steps.push('forgotten'),
  inDraft: async () => {},
  toDraft: async (why: 'edit' | 'unsure') => void marked.push(why),
})

function Chat() {
  useKeptMessages(options)
  return null
}
const root = createRoot(document.createElement('div'))
const open = () => act(async () => root.render(<Chat key={Math.random()} />))

beforeEach(() => {
  steps.length = 0
  marked.length = 0
  draft = { text: '', attachments: [] }
  hasMessage.mockReset()
  saves = true
})
afterEach(async () => {
  await act(async () => root.render(null))
  vi.useRealTimers()
})

it('one whose files still uploaded comes back with them, also when nobody answers', async () => {
  hasMessage.mockResolvedValue(undefined)
  left.messages = [message('preparing', [plan])]
  await open()
  expect(steps).toEqual([
    'back: And the plums|local',
    'not sent',
    'saved',
    'forgotten',
  ])
})

it('one that arrived is not offered again, whatever was noted of it', async () => {
  hasMessage.mockResolvedValue(true)
  left.messages = [message('preparing')]
  await open()
  expect(steps).toEqual(['saved', 'forgotten'])
})

it('one that arrived is not offered again, nor left in an old draft', async () => {
  hasMessage.mockResolvedValue(true)
  draft.text = 'And the plums '
  left.messages = [message('out')]
  await open()
  expect(steps).toEqual(['cleared', 'saved', 'forgotten'])
})

it('one that arrived leaves another draft alone', async () => {
  hasMessage.mockResolvedValue(true)
  draft.text = 'And the pears'
  left.messages = [message('out')]
  await open()
  expect(steps).toEqual(['saved', 'forgotten'])
})

// Prevents: words that were written on behind offered a second time, and a file that was
// stored since attached twice.
it('one whose words the draft has only brings what is missing of its files', async () => {
  left.messages = [
    { ...message('preparing', [plan]), wordsSaved: true },
    {
      ...message('preparing', [{ ...plan, id: 'b', name: 'map.pdf' }]),
      wordsSaved: true,
    },
  ]
  draft = {
    text: 'And the plums, please',
    // The chat had a plan.pdf before.
    attachments: [{ ...plan, id: 'stored', name: 'plan-2.pdf' }],
  }
  await open()
  expect(steps.filter((step) => step.startsWith('back'))).toEqual(['back: |b'])
})

// Prevents: one of two files that look the same gone without a word.
it('a file in the draft stands for one of the copy, not for two', async () => {
  const twins = [plan, { ...plan, id: 'twin' }]
  left.messages = [{ ...message('preparing', twins), wordsSaved: true }]
  draft = { text: 'Mine', attachments: [{ ...plan, id: 'stored' }] }
  await open()
  expect(steps[0]).toBe('back: |twin')
})

it('one whose files the page took with it names those the draft lacks', async () => {
  const lostFiles = ['plan.pdf', 'map.tar.gz'].map((name) => ({
    name,
    size: 3,
  }))
  left.messages = [{ ...message('preparing'), lostFiles }]
  draft = {
    text: 'And the plums',
    attachments: [{ ...plan, id: 'stored', name: 'map-2.tar.gz' }],
  }
  await open()
  expect(steps[0]).toBe('not sent: plan.pdf')
})

// Prevents: the second of two equal pictures gone without a word.
it('a stored file answers for one of those the page took with it', async () => {
  const lostFiles = [0, 1].map(() => ({ name: 'image.png', size: 3 }))
  left.messages = [{ ...message('preparing'), lostFiles }]
  draft = {
    text: 'And the plums',
    attachments: [{ ...plan, id: 'stored', name: 'image.png' }],
  }
  await open()
  expect(steps[0]).toBe('not sent: image.png')
})

it('several come back in the order they were sent', async () => {
  left.messages = [
    { ...message('preparing'), text: 'first' },
    { ...message('preparing'), text: 'second' },
  ]
  await open()
  // Each goes before what is there.
  expect(steps.filter((step) => step.startsWith('back'))).toEqual([
    'back: second|',
    'back: first|',
  ])
})

// Prevents: a message that arrived back in the composer after the next reload.
it('one that arrived is kept until the old draft is cleared for good', async () => {
  vi.useFakeTimers()
  hasMessage.mockResolvedValue(true)
  saves = false
  draft.text = 'And the plums'
  left.messages = [message('out')]
  await open()
  expect(steps).toEqual(['cleared', 'not saved'])
  saves = true
  await act(async () => vi.advanceTimersByTimeAsync(500))
  expect(steps.slice(2)).toEqual(['saved', 'forgotten'])
})

// A second `image.png` is `image-2.png` on its chip, and the session numbers it anew.
it('a picture numbered here and again by the session does not come back twice', async () => {
  const picture = {
    ...plan,
    name: 'image-2.png',
    file: new File(['png'], 'image.png'),
  }
  left.messages = [{ ...message('preparing', [picture]), wordsSaved: true }]
  draft = {
    text: 'Mine',
    attachments: [{ ...plan, id: 'stored', name: 'image-3.png' }],
  }
  await open()
  expect(steps.filter((step) => step.startsWith('back'))).toEqual([])
})

it('an old draft that still has the file of a message that arrived is cleared', async () => {
  hasMessage.mockResolvedValue(true)
  const lostFiles = [{ name: 'plan.pdf', size: 3 }]
  left.messages = [{ ...message('out'), lostFiles }]
  draft = { text: 'And the plums', attachments: [{ ...plan, id: 'stored' }] }
  await open()
  expect(steps[0]).toBe('cleared')
})

it('a short one is not taken for a word of the draft', async () => {
  left.messages = [{ ...message('preparing'), text: 'Continue' }]
  draft.text = 'Continue with the tests after that'
  await open()
  expect(steps[0]).toBe('back: Continue|')
})

it('one nobody can tell about comes back with a warning', async () => {
  hasMessage.mockResolvedValue(undefined)
  left.messages = [message('out')]
  await open()
  expect(steps[0]).toBe('back: And the plums|')
  expect(steps[1]).toBe('may be sent')
})

it('one the harness is still storing is asked for again', async () => {
  vi.useFakeTimers()
  hasMessage.mockResolvedValueOnce(false).mockResolvedValue(true)
  left.messages = [message('out')]
  await open()
  expect(steps).toEqual([])
  await act(async () => vi.advanceTimersByTimeAsync(3_000))
  expect(steps).toEqual(['saved', 'forgotten'])
})

it('its copy stays until the draft is saved, files and all', async () => {
  vi.useFakeTimers()
  saves = false
  left.messages = [message('preparing', [plan])]
  await open()
  expect(steps).toEqual(['back: And the plums|local', 'not sent', 'not saved'])
  saves = true
  await act(async () => vi.advanceTimersByTimeAsync(500))
  expect(steps.slice(3)).toEqual(['saved', 'forgotten'])
})

it('files already picked for the next message stay when a message of files arrived', async () => {
  hasMessage.mockResolvedValue(true)
  left.messages = [{ ...message('out', [plan]), text: '' }]
  draft = { text: '', attachments: [{ ...plan, id: 'another' }] }
  await open()
  expect(steps).toEqual(['saved', 'forgotten'])
})

it('words and files that the saved draft still has stand there once', async () => {
  left.messages = [message('preparing', [{ ...plan, attachmentId: 'a-1' }])]
  draft = { text: 'And the plums', attachments: [{ ...plan, id: 'a-1' }] }
  await open()
  expect(steps).toEqual(['not sent', 'saved', 'forgotten'])
})

const edit = (row: string, text: string) => ({
  ...message('preparing'),
  id: `edit of ${row}`,
  editOf: row,
  text,
})
type Shown = Pick<KeptEditOptions, 'editable' | 'listQueued'>
const removeQueued = vi.fn(async (_chat: string, id: string) => {
  steps.push(`out of the queue: ${id}`)
  return true
})
function Edits(props: Shown) {
  useKeptEdit({
    conversationId: 's-1',
    open: (id, { text }) => steps.push(`open ${id}: ${text}`),
    keepAsDraft: (_id, { text }, unsure) =>
      steps.push(`draft: ${text}${unsure ? ' (unsure)' : ''}`),
    saveDraft: async () => true,
    removeQueued,
    ...props,
  })
  return null
}
const waits = (id: string, change = {}) => ({
  id,
  text: 'And the plums',
  queuedAt: 1,
  held: true,
  plain: true,
  ...change,
})
const show = (props: Shown) =>
  act(async () => root.render(<Edits {...props} />))

it('an unsaved edit opens again once its message is on screen', async () => {
  left.edits = [edit('e_9', 'And the pears')]
  const listQueued = async () => [waits('e_9')]
  await show({ editable: [], listQueued })
  expect(steps).toEqual([])
  await show({ editable: [{ id: 'e_9' }], listQueued })
  await show({ editable: [{ id: 'e_9' }], listQueued })
  expect(steps).toEqual(['open e_9: And the pears', 'forgotten'])
})

// Prevents: the edit in the composer and the message as it was in the queue, both sent.
it('one that cannot be opened goes to the draft, and its message out of the queue', async () => {
  for (const change of [{ plain: false }, { text: 'See /skill:plan' }]) {
    steps.length = 0
    left.edits = [edit('e_9', 'And the pears')]
    await show({
      editable: [],
      listQueued: async () => [waits('e_9', change)],
    })
    await act(async () => root.render(null))
    expect(steps).toEqual([
      'out of the queue: e_9',
      'draft: And the pears',
      'forgotten',
    ])
  }
})

it('one whose message has gone goes to the draft', async () => {
  left.edits = [edit('e_9', 'And the pears')]
  await show({ editable: [], listQueued: async () => [] })
  expect(steps).toEqual(['draft: And the pears', 'forgotten'])
})

it('one that still waits when the chat is left goes to the draft', async () => {
  left.edits = [edit('e_9', 'And the pears')]
  removeQueued.mockRejectedValueOnce(new Error('timed out'))
  await show({ editable: [], listQueued: async () => [waits('e_9')] })
  await act(async () => root.render(null))
  expect(steps).toEqual(['draft: And the pears (unsure)', 'forgotten'])
  expect(marked).toEqual(['unsure'])
})

it('nothing is taken over while the queue cannot be read', async () => {
  left.edits = [edit('e_9', 'And the pears')]
  await show({
    editable: [],
    listQueued: async () => Promise.reject(new Error('starting')),
  })
  expect(steps).toEqual([])
  expect(left.edits).toHaveLength(1)
})

// Prevents: an edit that is in the composer already opened at its message as well, or that
// message taken out of the queue under another edit.
it('one that was in the composer before goes there alone', async () => {
  left.edits = [
    { ...edit('e_9', 'And the pears'), drafted: 'unsure' as const },
    edit('e_9', 'And the figs'),
  ]
  const listQueued = async () => [waits('e_9')]
  await show({ editable: [], listQueued })
  await show({ editable: [{ id: 'e_9' }], listQueued })
  expect(steps).toEqual([
    'draft: And the pears (unsure)',
    'forgotten',
    'open e_9: And the figs',
    'forgotten',
  ])
})
