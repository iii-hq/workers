// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { beginChatStart } from '@/lib/chat-start'
import { claimDraftSend, sendDraftWhenReady } from '@/lib/composer-insert'
import { holdMessage, releaseMessage } from '@/lib/held-message'
import { publishLiveDraft } from '@/lib/live-drafts'
import type { Conversation } from '@/types/chat'
import { useUnsentRows, useUnsentTexts } from './use-unsent-rows'

const draft = (
  id: string,
  extra: Partial<Conversation> = {},
): Conversation => ({
  id,
  title: 'New chat',
  model: null,
  messages: [],
  hydrated: true,
  draft: true,
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

let root: Root
let rows: string[] = []
let marked: string[] = []
let renders = 0

function Probe(props: { list: Conversation[]; open: string | null }) {
  renders += 1
  rows = useUnsentRows(props.list, props.open).map(
    (row) => `${row.conversation.id}: ${row.preview}`,
  )
  marked = [...useUnsentTexts(props.list, props.open).keys()]
  return null
}

const show = (list: Conversation[], open: string | null) =>
  act(async () => root.render(<Probe list={list} open={open} />))
const type = (id: string, text: string) =>
  act(async () => publishLiveDraft(id, text))

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.createElement('div'))
  renders = 0
})
afterEach(async () => {
  await act(async () => root.unmount())
  for (const id of ['a', 'b']) publishLiveDraft(id, undefined)
})

it('gives the open chat no row while it is typed in, and one once it is left', async () => {
  const list = [draft('a')]
  await show(list, 'a')
  const before = renders
  await type('a', 'half a thought')
  await type('a', 'half a thought more')
  expect(rows).toEqual([])
  expect(renders).toBe(before)
  await show(list, null)
  expect(rows).toEqual(['a: half a thought more'])
})

it('keeps the row of a draft that is opened as it was', async () => {
  const list = [draft('a', { draftText: 'first words' })]
  await show(list, null)
  await show(list, 'a')
  await type('a', 'other words')
  expect(rows).toEqual(['a: first words'])
})

it('counts the files of a chat without words, and skips a blank one', async () => {
  const file = { id: 'f', name: 'a.png', size: 1, type: 'image/png' }
  await show([draft('a', { draftAttachments: [file, file] }), draft('b')], null)
  expect(rows).toEqual(['a: 2 files'])
})

it("leaves out a page's own words until the person writes there", async () => {
  await show([draft('a', { draftText: 'Seed', placedDraft: true })], null)
  expect(rows).toEqual([])
  await type('a', 'Seed and mine')
  expect(rows).toEqual(['a: Seed and mine'])
})

it('shows no draft for a chat whose first message is on its way', async () => {
  sendDraftWhenReady('a', 'Go')
  const list = [draft('a', { draftText: 'Go' })]
  await show(list, 'a')
  expect(rows).toEqual([])
  claimDraftSend('a')
  await show(list, null)
  expect(rows).toEqual(['a: Go'])
})

it('leaves a chat that starts, or could not, to the list itself', async () => {
  const list = [draft('a', { draftText: 'the next words' })]
  await show(list, null)
  expect(rows).toEqual(['a: the next words'])
  const begun = beginChatStart('a')
  await act(async () => {})
  expect(rows).toEqual([])
  await act(async () => holdMessage(list[0], 'Go', []))
  await act(async () => begun?.end())
  expect(rows).toEqual([])
  await act(async () => releaseMessage('a'))
  expect(rows).toEqual(['a: the next words'])
})

it('keeps the row of a chat whose first send failed', async () => {
  const notice = { id: 'n', role: 'system', content: 'no', createdAt: 1 }
  const messages = [notice] as Conversation['messages']
  await show([draft('a', { draftText: 'Go', messages })], null)
  expect(rows).toEqual(['a: Go'])
})

it('drops the row of an open draft once it is emptied', async () => {
  const list = [draft('a', { draftText: 'first words' })]
  await show(list, null)
  await show(list, 'a')
  await type('a', '')
  expect(rows).toEqual([])
})

it('marks a started chat with unsent text, but not the open one', async () => {
  const chat = (id: string, draftText?: string) =>
    draft(id, { draft: false, draftText })
  const list = [chat('a', 'saved earlier'), chat('b')]
  await show(list, 'b')
  await type('b', 'and mine')
  expect(marked).toEqual(['a'])
  await show(list, 'a')
  expect(marked).toEqual(['b'])
})

it('takes the mark away once the text went out, whatever was saved before', async () => {
  await show([draft('a', { draft: false, draftText: 'saved earlier' })], null)
  expect(marked).toEqual(['a'])
  await type('a', '')
  expect(marked).toEqual([])
})
