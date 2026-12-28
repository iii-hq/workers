// @vitest-environment jsdom
import type { LexicalEditor } from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Attachment, ModelOption } from '@/types/chat'
import { Composer } from './Composer'
import { loadEditorText } from './LexicalShell'

/** A word that sets the model's effort, in both composers. */

const MODEL: ModelOption = {
  id: 'a::knows',
  label: 'Knows it',
  optionDescriptors: [
    {
      id: 'effort',
      label: 'Reasoning',
      type: 'select',
      options: [
        { id: 'high', label: 'High', isDefault: true },
        { id: 'max', label: 'Max' },
        { id: 'ultrathink', label: 'Ultrathink' },
      ],
      promptInjectedValues: ['ultrathink'],
    },
  ],
}
const WORDS = ['ultrathink']

let root: Root
let text = ''
const onThinkingLevelChange = vi.fn()
const onAttachmentsChange = vi.fn()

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
  Object.assign(Range.prototype, { getBoundingClientRect: () => new DOMRect() })
  Element.prototype.scrollIntoView = () => {}
  text = ''
  onThinkingLevelChange.mockReset()
  onAttachmentsChange.mockReset()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

const render = (props: Partial<React.ComponentProps<typeof Composer>> = {}) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <Composer
          model={MODEL.id}
          modelOptions={[MODEL]}
          promptWords={WORDS}
          permissionMode="manual"
          thinkingLevel="default"
          onModelChange={vi.fn()}
          onThinkingLevelChange={onThinkingLevelChange}
          onPermissionModeChange={vi.fn()}
          onSubmit={vi.fn()}
          onTextChange={(next) => {
            text = next
          }}
          onAttachmentsChange={onAttachmentsChange}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
const again = async (props: Parameters<typeof render>[0]) => {
  await act(async () => root.unmount())
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await render(props)
}
const field = () =>
  document.querySelector<HTMLElement>('[contenteditable="true"]')!
const write = (draft: string) =>
  act(async () => {
    const { __lexicalEditor } = field() as unknown as {
      __lexicalEditor: LexicalEditor
    }
    loadEditorText(__lexicalEditor, draft)
  })
const isFramed = () =>
  document.querySelector('.composer-card.composer-prompt-frame') !== null
const button = () =>
  document.querySelector<HTMLElement>(
    '.composer-desktop-toolbar [data-model-picker-trigger]',
  )!
const row = (label: string) =>
  document.querySelector<HTMLButtonElement>(`[data-effort-level="${label}"]`)
const pick = async (label: string) => {
  if (!row(label)) await act(async () => button().click())
  await act(async () => row(label)?.click())
}

// Prevents: the word sets a level and nothing on the screen says so.
it('shows the level for as long as the word stands there', async () => {
  await render()
  await write('think about it')
  expect(isFramed()).toBe(false)
  expect(button().textContent).toContain('High')
  await write('ultrathink about it')
  expect(isFramed()).toBe(true)
  expect(button().textContent).toContain('Ultrathink')
  expect(button().textContent).not.toContain('High')
  await write('about it')
  expect(isFramed()).toBe(false)
  expect(button().textContent).toContain('High')
  expect(onThinkingLevelChange).not.toHaveBeenCalled()
})

// Prevents: a model that takes it for an ordinary word promises more than it does.
it('is an ordinary word for another model', async () => {
  await render({
    modelOptions: [{ id: MODEL.id, label: 'Does not' }],
    promptWords: undefined,
  })
  await write('ultrathink about it')
  expect(isFramed()).toBe(false)
  expect(button().textContent).not.toContain('Ultrathink')
})

// Prevents: a saved draft opens without its level, or keeps it after a switch
// to a model that has none.
it('reads a draft it opens with, and again for another model', async () => {
  await render({ initialText: 'ultrathink about it' })
  expect(isFramed()).toBe(true)
  await render({ promptWords: undefined })
  expect(isFramed()).toBe(false)
  await render()
  expect(isFramed()).toBe(true)
})

// Prevents: two prefixes, or one that stays behind when another level is picked.
it('writes one prefix from the column, and another level takes it away', async () => {
  await render()
  await write('fix the build')
  await pick('Ultrathink')
  expect(text).toBe('Ultrathink:\nfix the build')
  expect(isFramed()).toBe(true)
  expect(row('Ultrathink')?.ariaChecked).toBe('true')
  await pick('Ultrathink')
  expect(text).toBe('Ultrathink:\nfix the build')
  // It is the last of the levels.
  const levels = [...document.querySelectorAll('[data-effort-level]')]
  expect(levels.map((one) => one.getAttribute('data-effort-level'))).toEqual([
    'High',
    'Max',
    'Ultrathink',
  ])
  expect(onThinkingLevelChange).not.toHaveBeenCalled()
  await pick('Max')
  expect(text).toBe('fix the build')
  expect(isFramed()).toBe(false)
  expect(onThinkingLevelChange).toHaveBeenCalledExactlyOnceWith('max')
})

// Prevents: a pick by mistake that only the person's own deleting undoes.
it('is one undo step', async () => {
  await render()
  await write('fix the build')
  await pick('Ultrathink')
  expect(text).toBe('Ultrathink:\nfix the build')
  await act(async () => {
    field().focus()
    field().dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'z',
        code: 'KeyZ',
        keyCode: 90,
        ctrlKey: true,
        bubbles: true,
        cancelable: true,
      }),
    )
  })
  expect(text).toBe('fix the build')
})

// Prevents: a click changes the level the sentence itself asks for.
it('locks the levels while the word stands in the sentence', async () => {
  await render()
  await write('please ultrathink')
  await act(async () => button().click())
  expect(document.body.textContent).toContain(
    'Your prompt contains "ultrathink" in the text.',
  )
  for (const label of ['High', 'Max', 'Ultrathink'])
    expect(row(label)?.disabled).toBe(true)
  expect(row('Ultrathink')?.ariaChecked).toBe('true')
})

// Prevents: a prefix in front of a command, which then never runs.
it('has no row for a draft that is a command', async () => {
  await render()
  await write('/deploy now')
  await act(async () => button().click())
  expect(row('Max')).not.toBeNull()
  expect(row('Ultrathink')).toBeNull()
  await write('/home/me/app.ts is broken')
  expect(row('Ultrathink')).not.toBeNull()
})

// Prevents: the draft is written anew without its files.
it('keeps the files, and starts an empty draft', async () => {
  const plan: Attachment = {
    id: 'plan',
    name: 'plan.txt',
    type: 'text/plain',
    size: 1,
  }
  await render({ initialAttachments: [plan], initialText: 'see this' })
  await pick('Ultrathink')
  expect(text).toMatch(/^Ultrathink:\n\s*see this$/)
  expect(field().textContent).toContain('plan.txt')
  await pick('High')
  expect(text.trim()).toBe('see this')
  expect(field().textContent).toContain('plan.txt')
  expect(onAttachmentsChange).not.toHaveBeenCalled()
  // Files lead a draft that is opened again, also in front of the prefix.
  await again({
    initialAttachments: [plan],
    initialText: 'Ultrathink:\nsee this',
  })
  await pick('High')
  expect(text.trim()).toBe('see this')
  expect(field().textContent).toContain('plan.txt')
  await write('')
  await pick('Ultrathink')
  expect(text).toBe('Ultrathink:\n')
  expect(isFramed()).toBe(true)
  await pick('High')
  expect(text).toBe('')
})
