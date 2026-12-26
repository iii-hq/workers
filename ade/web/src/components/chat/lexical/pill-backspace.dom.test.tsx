// @vitest-environment jsdom

import {
  $createNodeSelection,
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $selectAll,
  $setSelection,
  type LexicalEditor,
  type LexicalNode,
  type ParagraphNode,
} from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { LexicalShell } from '../LexicalShell'
import { $createAttachmentNode } from './AttachmentNode'
import { $createFileMentionNode } from './FileMentionNode'
import { $createFunctionMentionNode } from './FunctionMentionNode'
import { $createSlashCommandNode } from './SlashCommandNode'

vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: () => new Promise(() => {}),
}))

let container: HTMLDivElement
let root: Root
let editor: LexicalEditor

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})
afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

/** "see <pill> now" in the composer; answers the pill's key. */
async function open(create: () => LexicalNode): Promise<string> {
  let key = ''
  await act(async () => {
    root.render(
      <LexicalShell
        clearToken={0}
        onChange={() => {}}
        onSubmit={() => {}}
        initialContent={(instance) => {
          editor = instance
          const pill = create()
          key = pill.getKey()
          $getRoot().append(
            $createParagraphNode().append(
              $createTextNode('see '),
              pill,
              $createTextNode(' now'),
            ),
          )
        }}
      />,
    )
  })
  return key
}

async function press(key: 'Backspace' | 'Delete') {
  await act(async () => {
    container
      .querySelector('[aria-label="message composer"]')
      ?.dispatchEvent(
        new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
      )
  })
}
const select = (how: () => void) =>
  act(async () => editor.update(how, { discrete: true }))
const text = () =>
  editor.getEditorState().read(() => $getRoot().getTextContent())

describe.each([
  ['a skill', () => $createSlashCommandNode('/skill:review')],
  ['a file', () => $createFileMentionNode('src/app.ts')],
  ['a function', () => $createFunctionMentionNode('engine::echo')],
  [
    'an attachment',
    () =>
      $createAttachmentNode({
        id: 'a1',
        name: 'plan.pdf',
        size: 3,
        type: 'application/pdf',
      }),
  ],
])('%s in the composer', (_name, create) => {
  // Prevents: select all and Backspace takes the pill and leaves the words.
  it.each(['Backspace', 'Delete'] as const)(
    'goes with everything else that is selected on %s',
    async (key) => {
      await open(create)
      await select(() => void $selectAll())
      await press(key)
      expect(text()).toBe('')
    },
  )

  // Prevents: of several picked with Shift+click, one goes and the rest stay.
  it('goes with every other pill that is selected', async () => {
    const key = await open(create)
    await select(() => {
      const other = $createSlashCommandNode('/skill:plan')
      $getRoot().getLastChildOrThrow<ParagraphNode>().append(other)
      const selection = $createNodeSelection()
      selection.add(key)
      selection.add(other.getKey())
      $setSelection(selection)
    })
    await press('Backspace')
    expect(text()).toBe('see  now')
  })

  it.each(['Backspace', 'Delete'] as const)(
    'goes alone when only it is selected on %s',
    async (pressed) => {
      const key = await open(create)
      await select(() => {
        const selection = $createNodeSelection()
        selection.add(key)
        $setSelection(selection)
      })
      await press(pressed)
      expect(text()).toBe('see  now')
    },
  )
})
