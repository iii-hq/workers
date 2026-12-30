// @vitest-environment jsdom
import {
  $createNodeSelection,
  $createTextNode,
  $getRoot,
  $isElementNode,
  $selectAll,
  $setSelection,
  type LexicalEditor,
} from 'lexical'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { Composer } from './Composer'
import { $isAttachmentNode } from './lexical/AttachmentNode'

/** The "+" of today's message box on a desktop. */

let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches: false,
    media,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  // The command menu watches its own size.
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  // Lexical scrolls the caret into view; jsdom has no layout.
  const nowhere = new DOMRect()
  for (const prototype of [Range.prototype, Text.prototype, Element.prototype])
    Object.assign(prototype, {
      getBoundingClientRect: () => nowhere,
      getClientRects: () => [nowhere],
    })
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 60))
  })

async function render(props: Partial<ComponentProps<typeof Composer>> = {}) {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <Composer
          model="made-up::model"
          modelOptions={[]}
          permissionMode="manual"
          thinkingLevel="default"
          onModelChange={vi.fn()}
          onThinkingLevelChange={vi.fn()}
          onPermissionModeChange={vi.fn()}
          onSubmit={vi.fn()}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
  await settle()
}

const plus = () =>
  document.querySelector<HTMLElement>('[data-chat-options-trigger]')
const popup = () =>
  document.querySelector('[role="dialog"][aria-label="Files and chat options"]')
const box = () =>
  document.querySelector('.composer-editor') as HTMLElement & {
    __lexicalEditor: LexicalEditor
  }
const change = (update: () => void) =>
  act(async () => box().__lexicalEditor.update(update, { discrete: true }))
const words = () =>
  box()
    .__lexicalEditor.getEditorState()
    .read(() => $getRoot().getTextContent())

async function commands() {
  await act(async () => plus()?.click())
  await settle()
  const row = [...(popup()?.querySelectorAll('button') ?? [])].find((one) =>
    one.textContent?.startsWith('Commands'),
  )
  if (!row) throw new Error('no "Commands" in the list')
  await act(async () => row.click())
  await settle()
}

describe('"Commands"', () => {
  it('goes behind what is selected, and replaces nothing', async () => {
    await render({ initialText: 'Fix the export' })
    await change(() => void $selectAll())
    await commands()
    expect(words()).toBe('Fix the export /')
  })

  it('goes behind a selected file', async () => {
    await render({
      initialAttachments: [
        { id: 'a', name: 'plan.md', type: 'text/markdown', size: 1 },
      ],
    })
    await change(() => {
      const selection = $createNodeSelection()
      for (const node of $getRoot()
        .getChildren()
        .flatMap((line) => ($isElementNode(line) ? line.getChildren() : [])))
        if ($isAttachmentNode(node)) selection.add(node.getKey())
      $setSelection(selection)
    })
    // Words behind it stay behind it. The box puts the space after a file.
    await change(() => {
      const line = $getRoot().getFirstChild()
      if ($isElementNode(line)) line.append($createTextNode('and fix it'))
    })
    await commands()
    expect(words()).toBe(' / and fix it')
  })
})

// Prevents: a menu that opens by itself, long after somebody asked for it.
it('asked for while it has nothing to list, the menu stays closed for good', async () => {
  await render({ blocked: true, settingsRequest: 1 })
  expect(plus()).toBeNull()
  await render({ blocked: true, settingsRequest: 2 })
  await render({ settingsRequest: 2 })
  expect(plus()).not.toBeNull()
  expect(popup()).toBeNull()
})
