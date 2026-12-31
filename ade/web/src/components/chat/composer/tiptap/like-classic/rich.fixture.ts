import type { Editor } from '@tiptap/core'
import { afterAll, expect, vi } from 'vitest'
import { buildDocJson } from '@/lib/composer-editor/from-markdown'

/**
 * Runs a test written for the classic composer on the rich one: call this,
 * then import that test. One test file each, or their mocks and hooks mix.
 * A test whose own mocks have to reach what the composer draws is handed over
 * as `test`: it is imported before the composer then.
 */
export async function onRichComposer(
  test?: () => Promise<unknown>,
): Promise<void> {
  vi.doMock('../../../Composer', async () => {
    const { RichComposerFromProps } = await import('./props.fixture')
    return { Composer: RichComposerFromProps }
  })
  vi.doMock('@/lib/composer-choice', async (original) => ({
    ...(await original<object>()),
    useComposerChoice: () => 'rich',
  }))
  vi.doMock('../../../LexicalShell', async (original) => ({
    ...(await original<object>()),
    loadEditorText,
  }))
  // What a test does to Lexical itself: the caret to the end, then typing.
  vi.doMock('lexical', async (original) => ({
    ...(await original<object>()),
    $getRoot: () => ({
      getLastChild: () => ({
        selectEnd: () =>
          richEditor().commands.setTextSelection(
            richEditor().state.doc.content.size,
          ),
      }),
    }),
    $getSelection: () => ({
      insertText: (text: string) =>
        richEditor().view.dispatch(richEditor().state.tr.insertText(text)),
    }),
  }))
  Object.defineProperty(HTMLElement.prototype, '__lexicalEditor', {
    configurable: true,
    get(this: HTMLElement) {
      return {
        field: this,
        update: (run: () => void) => run(),
        focus: () => richEditor().commands.focus(),
        blur: () => richEditor().commands.blur(),
      }
    },
  })
  // Proof that the mocks took: the classic composer draws no such editor.
  let drawn = false
  const seen = new MutationObserver(() => {
    drawn ||= document.querySelector('.composer-rich') !== null
  })
  seen.observe(document, { childList: true, subtree: true })
  afterAll(() => {
    seen.disconnect()
    expect(drawn).toBe(true)
  })
  // ProseMirror measures the caret; jsdom has no layout.
  const nowhere = new DOMRect()
  for (const prototype of [Range.prototype, Element.prototype]) {
    Object.assign(prototype, {
      getClientRects: () => [nowhere],
      getBoundingClientRect: () => nowhere,
    })
  }
  // The chat loads it when it is needed. Here it is there before the first
  // test, so none depends on how long that takes.
  await test?.()
  await import('../RichComposer')
}

const richEditor = (
  field = document.querySelector('[contenteditable="true"]'),
): Editor => (field as unknown as { editor: Editor }).editor

/** The classic tests write into Lexical through this; here it is the rich editor. */
function loadEditorText(
  { field }: { field?: HTMLElement },
  text: string,
): void {
  // `commands` starts a transaction each time it is read, so read it twice.
  const editor = richEditor(field)
  editor.commands.setContent(buildDocJson(text), { emitUpdate: true })
  editor.commands.focus('end')
}
