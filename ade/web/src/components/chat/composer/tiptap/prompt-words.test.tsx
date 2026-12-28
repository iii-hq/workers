// @vitest-environment jsdom
import { undo } from '@tiptap/pm/history'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { insertIntoComposer } from '@/lib/composer-insert'
import {
  resetSkillPhrasesForTests,
  seedSkillPhrasesForTests,
} from '@/lib/skill-phrase-source'
import type { ModelOption } from '@/types/chat'
import { RichComposerFromProps } from './like-classic/props.fixture'

/** What only the rich composer does with a model's word: it lights it up. */

vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<object>()),
  getIiiClient: async () => ({}),
}))

const MODEL: ModelOption = {
  id: 'a::knows',
  label: 'Knows it',
  optionDescriptors: [
    {
      id: 'effort',
      label: 'Reasoning',
      type: 'select',
      options: [{ id: 'high', label: 'High', isDefault: true }],
      promptInjectedValues: ['ultrathink'],
    },
  ],
}
const WORDS = ['ultrathink']

type Props = Parameters<typeof RichComposerFromProps>[0]
let root: Root
let text = ''
const onSubmit = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  for (const prototype of [Range.prototype, Element.prototype]) {
    Object.assign(prototype, {
      getClientRects: () => [new DOMRect()],
      getBoundingClientRect: () => new DOMRect(),
    })
  }
  Object.assign(document, { elementFromPoint: () => null })
  Element.prototype.scrollIntoView = () => {}
  resetSkillPhrasesForTests()
  text = ''
  onSubmit.mockReset()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

const render = (props: Partial<Props> = {}) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <RichComposerFromProps
          model={MODEL.id}
          modelOptions={[MODEL]}
          promptWords={WORDS}
          permissionMode="manual"
          thinkingLevel="default"
          onModelChange={vi.fn()}
          onThinkingLevelChange={vi.fn()}
          onPermissionModeChange={vi.fn()}
          onSubmit={onSubmit}
          onTextChange={(next) => {
            text = next
          }}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
const open = async (initialText: string, props: Partial<Props> = {}) => {
  await act(async () => root.unmount())
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await render({ initialText, ...props })
}
const field = () => document.querySelector<HTMLElement>('.composer-rich')!
const editor = () =>
  (field() as unknown as { editor: import('@tiptap/core').Editor }).editor
const type = (words: string) =>
  act(async () => {
    for (const char of words)
      editor().view.dispatch(editor().state.tr.insertText(char))
  })
const lit = () =>
  [...field().querySelectorAll('.composer-prompt-word')].map(
    (word) => word.textContent,
  )
const isFramed = () => document.querySelector('.composer-prompt-frame') !== null
const pick = async (label: string) => {
  const row = () =>
    document.querySelector<HTMLElement>(`[data-effort-level="${label}"]`)
  if (!row())
    await act(async () =>
      document
        .querySelector<HTMLElement>('[data-model-picker-trigger]')
        ?.click(),
    )
  await act(async () => row()?.click())
}

// Prevents: the draft itself changes, or the light stays when the word is gone.
it('lights the word up while it is typed, and only draws it', async () => {
  await render()
  await type('please ultrathin')
  expect(lit()).toEqual([])
  await type('k')
  expect(lit()).toEqual(['ultrathink'])
  expect(isFramed()).toBe(true)
  await type('ing')
  expect(lit()).toEqual([])
  expect(isFramed()).toBe(false)
  expect(text).toBe('please ultrathinking')
  await open('ultrathink', { promptWords: undefined })
  expect(lit()).toEqual([])
})

// Prevents: the frame says one thing and the words another, in the blocks this
// box draws without their Markdown.
it.each([
  ['# Ultrathink: x', ['Ultrathink']],
  ['- one\n- Ultrathink two', ['Ultrathink']],
  ['**ultrathink** and *ultrathink*', ['ultrathink', 'ultrathink']],
  ['> ultrathink', []],
  ['```\nultrathink\n```', []],
  ['the `ultrathink` flag', []],
  ['say "ultrathink"', []],
  ['#file(docs/ultrathink.md) is long', []],
  ['one\n\n```\ntwo\n```\nultrathink', ['ultrathink']],
])('lights what counts in %j', async (draft, words) => {
  await open(draft)
  expect(lit()).toEqual(words)
  expect(isFramed()).toBe(words.length > 0)
})

// Prevents: the levels of a heading or a list can be clicked, and the click
// finds no prefix to take away.
it.each(['# Ultrathink: x', '- Ultrathink: x'])(
  'has no prefix in %j',
  async (draft) => {
    await open(draft)
    await pick('High')
    expect(document.body.textContent).toContain('Your prompt contains')
  },
)

// Prevents: a phrase of a skill loses its mark, or the word its light.
it('shares a word with a phrase of a skill', async () => {
  seedSkillPhrasesForTests([
    {
      id: 'deep',
      title: 'Deep',
      description: 'Goes deep',
      phrases: ['ultrathink'],
      phrases_by: 'person',
      source: { kind: 'global' },
      modified_at: '',
      disable_model_invocation: false,
    },
  ])
  await render()
  await type('ultrathink it')
  const word = field().querySelector('.composer-prompt-word')
  expect(word?.classList.contains('composer-phrase')).toBe(true)
  expect(word?.textContent).toBe('ultrathink')
  await act(async () =>
    document.querySelector<HTMLElement>('[aria-label="send message"]')?.click(),
  )
  expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
    text: 'ultrathink it',
    skills: ['deep'],
    attachments: [],
  })
  // The next draft is read too.
  expect(isFramed()).toBe(false)
  await type('ultrathink')
  expect(lit()).toEqual(['ultrathink'])
})

// Prevents: a click on a level deletes the file that stands behind the prefix.
it('takes the prefix away and leaves the file behind it', async () => {
  const plan = { id: 'plan', name: 'plan.txt', type: 'text/plain', size: 1 }
  const onAttachmentsChange = vi.fn()
  await open('what is this', {
    initialAttachments: [plan],
    onAttachmentsChange,
  })
  await act(async () => {
    editor().view.dispatch(editor().state.tr.insertText('ultrathink: ', 1))
  })
  const { firstChild } = editor().state.doc
  expect(firstChild?.textContent).toMatch(/^ultrathink: \s*what is this$/)
  expect(lit()).toEqual(['ultrathink'])
  await pick('High')
  expect(isFramed()).toBe(false)
  expect(text.trim()).toBe('what is this')
  expect(field().textContent).toContain('plan.txt')
  expect(onAttachmentsChange).not.toHaveBeenCalled()
})

// Prevents: a pick moves the caret, joins the typing before it as one undo
// step, or writes the rest of the draft anew.
it('writes the prefix around the caret, as one step', async () => {
  await render()
  await act(async () => insertIntoComposer('- one\n- **two** `three`'))
  await act(async () => void editor().commands.setTextSelection(5))
  const behind = () => {
    const { doc, selection } = editor().state
    return doc.textBetween(selection.from, doc.content.size, ' ')
  }
  const before = { text, behind: behind() }
  await pick('Ultrathink')
  expect(text).toBe(`Ultrathink:\n${before.text}`)
  expect(behind()).toBe(before.behind)
  expect(lit()).toEqual(['Ultrathink'])
  await act(async () => void undo(editor().state, editor().view.dispatch))
  expect(text).toBe(before.text)
  await pick('Ultrathink')
  await pick('High')
  expect(text).toBe(before.text)
  expect(behind()).toBe(before.behind)
})
