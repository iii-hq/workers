// @vitest-environment jsdom
import { act, useEffect, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { KeptWorkspace } from '@/components/workspace/kept-workspaces'
import type { Attachment } from '@/types/chat'
import { useDraftOnReturn } from './use-draft-on-return'

const drafts = new Map<string, string>()
let files: Attachment[] = []
const store = {
  getDraftText: (id: string) => drafts.get(id) || undefined,
  // A new list at every read, as the chat's is once a file stands in the words.
  getDraftAttachments: () =>
    files.length > 0 ? files.map((file) => ({ ...file })) : undefined,
}

/** A composer as the chat has it: it reads the draft once, as it mounts. */
function Composer() {
  return (
    <textarea
      defaultValue={store.getDraftText('chat')}
      onInput={(event) => drafts.set('chat', event.currentTarget.value)}
    />
  )
}
let held = ''
function Chat() {
  const [generation, setGeneration] = useState(0)
  useDraftOnReturn('chat', store, () => setGeneration((n) => n + 1))
  // As the chat does with an answer that could not be sent before it was left.
  useEffect(
    () => () => {
      if (held) drafts.set('chat', held)
      held = ''
    },
    [],
  )
  return <Composer key={generation} />
}

let root: Root
let host: HTMLElement
const show = (shown: string) =>
  act(async () =>
    root.render(
      ['one', 'two'].map((id) => (
        <KeptWorkspace key={id} shown={id === shown}>
          <section id={id}>
            <Chat />
          </section>
        </KeptWorkspace>
      )),
    ),
  )
const composer = (id: string) =>
  host.querySelector<HTMLTextAreaElement>(`#${id} textarea`)
const type = (id: string, text: string) =>
  act(async () => {
    const field = composer(id)
    if (!field) throw new Error(`no composer in ${id}`)
    field.value = text
    field.dispatchEvent(new Event('input', { bubbles: true }))
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  drafts.clear()
  files = []
  held = ''
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

it('drops a text that was sent from another workspace meanwhile', async () => {
  await show('one')
  await type('one', 'send this once')
  await show('two')
  expect(composer('two')?.value).toBe('send this once')
  await type('two', '')
  await show('one')
  expect(composer('one')?.value).toBe('')
})

it('leaves the composer alone when nothing changed', async () => {
  await show('one')
  await type('one', 'half a thought')
  const field = composer('one')
  await show('two')
  await show('one')
  expect(composer('one')).toBe(field)
  expect(field?.value).toBe('half a thought')
})

it('shows an answer the chat put into its draft as it was left', async () => {
  await show('one')
  held = 'an answer that waits'
  await show('none')
  await show('one')
  expect(composer('one')?.value).toBe('an answer that waits')
})

it('leaves the composer alone while its files stand where they stood, and refills it when one moved', async () => {
  files = [
    { id: 'plan', name: 'plan.txt', type: 'text/plain', size: 1, offset: 4 },
  ]
  await show('one')
  await type('one', 'see  here')
  const field = composer('one')
  await show('two')
  await show('one')
  expect(composer('one')).toBe(field)
  await show('two')
  files = [{ ...files[0], offset: 9 }]
  await show('one')
  expect(composer('one')).not.toBe(field)
})
