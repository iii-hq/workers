// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { KeptMessage } from '@/lib/outbox'
import type { Attachment } from '@/types/chat'
import {
  type KeptEditOptions,
  type KeptMessagesOptions,
  useKeptEdit,
  useKeptMessages,
} from './use-kept-messages'

const left = vi.hoisted(() => ({
  messages: [] as (KeptMessage & { done: () => Promise<void> })[],
  edits: [] as (KeptMessage & { done: () => Promise<void> })[],
}))
vi.mock('@/lib/outbox', () => ({
  takeOverMessages: async () => left.messages.splice(0),
  takeOverEdits: async () => left.edits.splice(0),
}))

const steps: string[] = []
let draft = { text: '', attachments: [] as Attachment[] }
const hasMessage = vi.fn()
const options: KeptMessagesOptions = {
  conversationId: 's-1',
  isNew: false,
  hasMessage,
  draft: () => draft,
  putBack: (_id, copy) => {
    steps.push(`back: ${copy.text}|${copy.attachments.map((a) => a.id)}`)
  },
  clearDraft: () => steps.push('cleared'),
  saveDraft: async () => steps.push('saved'),
  tell: (_id, _copy, unsure) => steps.push(unsure ? 'may be sent' : 'not sent'),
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
})

function Chat() {
  useKeptMessages(options)
  return null
}
const root = createRoot(document.createElement('div'))
const open = () => act(async () => root.render(<Chat key={Math.random()} />))

beforeEach(() => {
  steps.length = 0
  draft = { text: '', attachments: [] }
  hasMessage.mockReset()
})
afterEach(() => act(async () => root.render(null)))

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

it('one nobody can tell about comes back with a warning', async () => {
  hasMessage.mockResolvedValue(undefined)
  left.messages = [message('out')]
  await open()
  expect(steps[0]).toBe('back: And the plums|')
  expect(steps[1]).toBe('may be sent')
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
function Edits(props: Pick<KeptEditOptions, 'editable' | 'listQueued'>) {
  useKeptEdit({
    conversationId: 's-1',
    open: (id, { text }) => steps.push(`open ${id}: ${text}`),
    keepAsDraft: (_id, { text }) => steps.push(`draft: ${text}`),
    ...props,
  })
  return null
}
const waits = (id: string, plain = true) => ({
  id,
  text: 'And the plums',
  queuedAt: 1,
  held: true,
  plain,
})

it('an unsaved edit opens again once its message is on screen', async () => {
  left.edits = [edit('e_9', 'And the pears')]
  const show = (editable: { id: string }[]) =>
    act(async () =>
      root.render(
        <Edits editable={editable} listQueued={async () => [waits('e_9')]} />,
      ),
    )
  await show([])
  expect(steps).toEqual([])
  await show([{ id: 'e_9' }])
  await show([{ id: 'e_9' }])
  expect(steps).toEqual(['open e_9: And the pears'])
})

it('an edit whose message has gone, or has files, goes to the draft', async () => {
  left.edits = [edit('e_8', 'And the pears'), edit('e_9', 'And the figs')]
  await act(async () =>
    root.render(
      <Edits
        editable={[{ id: 'e_9' }]}
        listQueued={async () => [waits('e_9', false)]}
      />,
    ),
  )
  expect(steps).toEqual([
    'draft: And the figs',
    'forgotten',
    'draft: And the pears',
    'forgotten',
  ])
})
