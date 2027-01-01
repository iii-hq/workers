// @vitest-environment jsdom

import { $createCodeNode, $isCodeNode } from '@lexical/code-core'
import {
  $createListItemNode,
  $createListNode,
  $isListItemNode,
  $isListNode,
} from '@lexical/list'
import {
  $createLineBreakNode,
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $getSelection,
  $isParagraphNode,
  $isRangeSelection,
  BEFORE_INPUT_COMMAND,
  CLEAR_EDITOR_COMMAND,
  COMMAND_PRIORITY_NORMAL,
  type ElementNode,
  HISTORY_MERGE_TAG,
  KEY_ENTER_COMMAND,
  type LexicalEditor,
  PASTE_COMMAND,
  REDO_COMMAND,
  UNDO_COMMAND,
} from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { allowsWhileTyping } from '@/hooks/use-keybindings'
import { insertIntoComposer } from '@/lib/composer-insert'
import type { FunctionEntry } from '@/lib/functions'
import { saveSendKey } from '@/lib/send-key'
import {
  expandSlashInvocations,
  setDynamicSlashEntries,
} from '@/lib/slash-commands'
import { LexicalShell, loadEditorText } from './LexicalShell'
import { $exportComposerMarkdown } from './lexical/composer-markdown'

vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  // The / palette fetches skills when it opens; keep that fetch pending.
  getIiiClient: () => new Promise(() => {}),
}))

const harnessCommands = vi.hoisted(() => vi.fn())
vi.mock('@/lib/slash-commands', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  fetchHarnessCommands: harnessCommands,
}))

let container: HTMLDivElement
let root: Root

const MAC_UA =
  'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36'
const WINDOWS_UA =
  'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36'

/** `shortcutPlatform()` reads the user agent, and jsdom's own names neither
 *  platform; the suite runs as a Mac unless a test says otherwise. */
function setUserAgent(value: string) {
  Object.defineProperty(navigator, 'userAgent', { value, configurable: true })
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // The editor scrolls to its caret; jsdom has no layout.
  Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  setUserAgent(MAC_UA)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
  localStorage.clear()
  // Back to the prototype's getter.
  Reflect.deleteProperty(navigator, 'userAgent')
})

/** A paragraph reading `text`. */
function $paragraph(text: string) {
  const paragraph = $createParagraphNode()
  paragraph.append($createTextNode(text))
  $getRoot().append(paragraph)
}

/** A paragraph reading `hello` — the default draft. */
function $helloParagraph() {
  $paragraph('hello')
}

/** Mount a real Lexical composer with a draft, caret at its end, and a submit spy. */
async function renderComposer({
  disabled = false,
  content = $helloParagraph,
  place = () => $getRoot().selectEnd(),
  onHistoryNav,
  functionEntries,
  slashCompact,
  slashHarness,
}: {
  disabled?: boolean
  /** Offer `/compact` in the `/` menu; the shell's default (yes) when absent. */
  slashCompact?: boolean
  /** The chat's harness; iii when absent. */
  slashHarness?: string
  content?: () => void
  /** The `@` menu's catalog; none by default. */
  functionEntries?: FunctionEntry[]
  /** Where the caret goes once mounted; the end of the draft by default. */
  place?: () => void
  onHistoryNav?: (direction: 'up' | 'down') => string | null
} = {}) {
  const onSubmit = vi.fn()
  const onChange = vi.fn<(text: string) => void>()
  let editor!: LexicalEditor
  await act(async () => {
    root.render(
      <LexicalShell
        clearToken={0}
        disabled={disabled}
        onChange={onChange}
        onSubmit={onSubmit}
        onHistoryNav={onHistoryNav}
        functionEntries={functionEntries}
        slashCompact={slashCompact}
        slashHarness={slashHarness}
        initialContent={(instance) => {
          editor = instance
          content()
        }}
      />,
    )
  })
  await act(async () => {
    editor.update(place, { discrete: true })
    // Let the DOM selectionchange event settle inside React's act scope.
    await new Promise<void>((resolve) => setTimeout(resolve, 0))
  })
  const editable = container.querySelector<HTMLElement>(
    '[aria-label="message composer"]',
  )
  if (!editable) throw new Error('Composer not mounted')
  return { editor, editable, onSubmit, onChange }
}

/** Dispatch a cancelable keydown and flush the resulting editor updates. */
async function pressKey(
  editable: HTMLElement,
  key: 'Enter' | 'ArrowDown',
  modifiers: KeyboardEventInit = {},
) {
  const event = new KeyboardEvent('keydown', {
    key,
    code: key,
    keyCode: key === 'Enter' ? 13 : 40,
    bubbles: true,
    cancelable: true,
    ...modifiers,
  })
  await act(async () => {
    editable.dispatchEvent(event)
  })
  return event
}

async function pressEnter(editable: HTMLElement, modifiers: KeyboardEventInit) {
  return pressKey(editable, 'Enter', modifiers)
}

/** Let the typeahead's state, portal and effects catch up. */
async function settle() {
  for (let i = 0; i < 5; i++) {
    await act(async () => {
      await new Promise<void>((resolve) => setTimeout(resolve, 0))
    })
  }
}

/** What a submit would send: the editor as composer markdown. */
function markdown(editor: LexicalEditor): string {
  return editor.getEditorState().read(() => $exportComposerMarkdown())
}

// Enter sends from anywhere, Shift+Enter always breaks the line, and Mod+Enter
// (⌘↵ on a Mac — the suite's default, see the top of the file — Ctrl+Enter
// elsewhere) sends too.
describe('workspace chords through the composer', () => {
  it('hands the workspace keys back while it holds the caret, and no others', async () => {
    const { editable } = await renderComposer()
    for (const action of [
      'workspace.create',
      'workspace.close',
      'workspace.next',
    ])
      expect(allowsWhileTyping(editable, action)).toBe(true)
    // Keys that spell text stay the composer's.
    expect(allowsWhileTyping(editable, 'palette.open')).toBe(false)
  })
})

describe('what the composer reports', () => {
  it('is what changed, not a caret that moved or the focus', async () => {
    const { editor, onChange } = await renderComposer()
    onChange.mockClear()
    await act(async () => {
      editor.focus()
      editor.update(() => void $getRoot().selectStart())
    })
    await settle()
    expect(onChange).not.toHaveBeenCalled()
    await act(async () => editor.update(() => $paragraph('more')))
    await settle()
    expect(onChange).toHaveBeenCalledExactlyOnceWith('hello\nmore')
  })

  it('has a change that was made quietly with the next update', async () => {
    const { editor, onChange } = await renderComposer()
    onChange.mockClear()
    await act(async () =>
      editor.update(() => $paragraph('more'), { tag: HISTORY_MERGE_TAG }),
    )
    await settle()
    await act(async () => editor.update(() => void $getRoot().selectStart()))
    await settle()
    expect(onChange).toHaveBeenCalledExactlyOnceWith('hello\nmore')
  })
})

describe('composer keyboard submission', () => {
  it('Enter submits once without inserting a newline', async () => {
    const { editor, editable, onSubmit } = await renderComposer()
    const event = await pressEnter(editable, {})

    expect(onSubmit).toHaveBeenCalledTimes(1)
    expect(event.defaultPrevented).toBe(true)
    expect(markdown(editor)).toBe('hello')
  })

  it('Shift+Enter inserts a newline and never submits', async () => {
    const { editor, editable, onSubmit } = await renderComposer()
    await pressEnter(editable, { shiftKey: true })

    expect(onSubmit).not.toHaveBeenCalled()
    expect(markdown(editor)).toBe('hello\n')
  })

  it.each([
    ['Alt+Enter', { altKey: true }],
    ['Ctrl+Enter on a Mac', { ctrlKey: true }],
    ['Cmd+Shift+Enter', { metaKey: true, shiftKey: true }],
  ] as const)(
    '%s inserts a newline and never submits',
    async (_, modifiers) => {
      const { editor, editable, onSubmit } = await renderComposer()
      await pressEnter(editable, modifiers)

      expect(onSubmit).not.toHaveBeenCalled()
      expect(markdown(editor)).toBe('hello\n')
    },
  )

  it('Enter submits with prose selected, without replacing the selection', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      place: () => {
        const text = $getRoot().getAllTextNodes()[0]
        text.select(1, 4)
      },
    })
    const event = await pressEnter(editable, {})

    expect(onSubmit).toHaveBeenCalledTimes(1)
    expect(event.defaultPrevented).toBe(true)
    expect(markdown(editor)).toBe('hello')
  })

  it('Cmd+Enter submits once without inserting a newline', async () => {
    const { editor, editable, onSubmit } = await renderComposer()
    const event = await pressEnter(editable, { metaKey: true })

    expect(onSubmit).toHaveBeenCalledTimes(1)
    expect(event.defaultPrevented).toBe(true)
    expect(markdown(editor)).toBe('hello')
  })

  it('Ctrl+Enter submits on Windows and Linux', async () => {
    setUserAgent(WINDOWS_UA)
    const { editor, editable, onSubmit } = await renderComposer()
    const event = await pressEnter(editable, { ctrlKey: true })

    expect(onSubmit).toHaveBeenCalledTimes(1)
    expect(event.defaultPrevented).toBe(true)
    expect(markdown(editor)).toBe('hello')
  })

  it.each([
    ['Enter', {}],
    ['Cmd+Enter', { metaKey: true }],
  ] as const)(
    'does not submit a disabled composer with %s',
    async (_, modifiers) => {
      const { editable, onSubmit } = await renderComposer({ disabled: true })
      await pressEnter(editable, modifiers)

      expect(onSubmit).not.toHaveBeenCalled()
    },
  )

  // Desktop Safari fires the Enter that confirms an IME candidate after
  // compositionend, with keyCode 229; the others flag it isComposing.
  it.each([
    ['isComposing', { isComposing: true }],
    ['keyCode 229', { keyCode: 229 }],
  ] as const)(
    'leaves the Enter that confirms an IME candidate (%s) to the IME',
    async (_, init) => {
      const { editor, editable, onSubmit } = await renderComposer()
      const event = await pressEnter(editable, init)

      expect(onSubmit).not.toHaveBeenCalled()
      expect(event.defaultPrevented).toBe(false)
      expect(markdown(editor)).toBe('hello')
    },
  )
})

// The Settings send key: with ⌘↵ or Shift+Enter chosen, a bare Enter breaks
// the line (structure included) and only the chosen chord sends; ⌘↵ sends
// under every choice.
describe('composer send key preference', () => {
  function $bulletList(text: string) {
    const list = $createListNode('bullet')
    const item = $createListItemNode()
    item.append($createTextNode(text))
    list.append(item)
    $getRoot().append(list)
  }

  describe('Cmd/Ctrl + Enter', () => {
    beforeEach(() => saveSendKey('mod-enter'))

    it.each([
      ['Enter', {}],
      ['Shift+Enter', { shiftKey: true }],
    ] as const)(
      '%s inserts a newline and never submits',
      async (_, modifiers) => {
        const { editor, editable, onSubmit } = await renderComposer()
        await pressEnter(editable, modifiers)

        expect(onSubmit).not.toHaveBeenCalled()
        expect(markdown(editor)).toBe('hello\n')
      },
    )

    it('Cmd+Enter submits on a Mac', async () => {
      const { editor, editable, onSubmit } = await renderComposer()
      const event = await pressEnter(editable, { metaKey: true })

      expect(onSubmit).toHaveBeenCalledTimes(1)
      expect(event.defaultPrevented).toBe(true)
      expect(markdown(editor)).toBe('hello')
    })

    it('Ctrl+Enter submits on Windows and Linux', async () => {
      setUserAgent(WINDOWS_UA)
      const { editable, onSubmit } = await renderComposer()
      await pressEnter(editable, { ctrlKey: true })

      expect(onSubmit).toHaveBeenCalledTimes(1)
    })

    it('Enter inside a list item starts the next item', async () => {
      const { editor, editable, onSubmit } = await renderComposer({
        content: () => $bulletList('one'),
      })
      await pressEnter(editable, {})

      expect(onSubmit).not.toHaveBeenCalled()
      editor.getEditorState().read(() => {
        const list = $getRoot().getFirstChild()
        expect($isListNode(list) && list.getChildrenSize()).toBe(2)
      })
    })
  })

  describe('Alt + Enter', () => {
    beforeEach(() => saveSendKey('alt-enter'))

    it.each([
      ['Alt+Enter', { altKey: true }],
      ['Cmd+Enter', { metaKey: true }],
    ] as const)(
      '%s submits without inserting a newline',
      async (_, modifiers) => {
        const { editor, editable, onSubmit } = await renderComposer()
        const event = await pressEnter(editable, modifiers)

        expect(onSubmit).toHaveBeenCalledTimes(1)
        expect(event.defaultPrevented).toBe(true)
        expect(markdown(editor)).toBe('hello')
      },
    )

    it.each([
      ['Enter', {}],
      ['Shift+Enter', { shiftKey: true }],
    ] as const)(
      '%s inserts a newline and never submits',
      async (_, modifiers) => {
        const { editor, editable, onSubmit } = await renderComposer()
        await pressEnter(editable, modifiers)

        expect(onSubmit).not.toHaveBeenCalled()
        expect(markdown(editor)).toBe('hello\n')
      },
    )

    it('Alt+Enter submits on Windows and Linux', async () => {
      setUserAgent(WINDOWS_UA)
      const { editable, onSubmit } = await renderComposer()
      await pressEnter(editable, { altKey: true })

      expect(onSubmit).toHaveBeenCalledTimes(1)
    })
  })

  describe('Shift + Enter', () => {
    beforeEach(() => saveSendKey('shift-enter'))

    it.each([
      ['Shift+Enter', { shiftKey: true }],
      ['Cmd+Enter', { metaKey: true }],
    ] as const)(
      '%s submits without inserting a newline',
      async (_, modifiers) => {
        const { editor, editable, onSubmit } = await renderComposer()
        const event = await pressEnter(editable, modifiers)

        expect(onSubmit).toHaveBeenCalledTimes(1)
        expect(event.defaultPrevented).toBe(true)
        expect(markdown(editor)).toBe('hello')
      },
    )

    it('Enter inserts a newline and never submits', async () => {
      const { editor, editable, onSubmit } = await renderComposer()
      await pressEnter(editable, {})

      expect(onSubmit).not.toHaveBeenCalled()
      expect(markdown(editor)).toBe('hello\n')
    })

    it('Enter on a ``` line opens a code block', async () => {
      const { editor, editable, onSubmit } = await renderComposer({
        content: () => $paragraph('```ts'),
      })
      await pressEnter(editable, {})

      expect(onSubmit).not.toHaveBeenCalled()
      editor.getEditorState().read(() => {
        expect($isCodeNode($getRoot().getFirstChild())).toBe(true)
      })
    })
  })

  it('follows a change made while the composer is open', async () => {
    const { editor, editable, onSubmit } = await renderComposer()
    await act(async () => saveSendKey('mod-enter'))
    await pressEnter(editable, {})

    expect(onSubmit).not.toHaveBeenCalled()
    expect(markdown(editor)).toBe('hello\n')

    await act(async () => saveSendKey('enter'))
    await pressEnter(editable, {})
    expect(onSubmit).toHaveBeenCalledTimes(1)
  })
})

// A menu that shows options consumes Enter to pick one; a trigger that
// matches nothing shows no menu and leaves Enter to send.
describe('composer keyboard submission with a typeahead', () => {
  const functionEntries: FunctionEntry[] = [
    { id: 'shell::exec', description: 'run a shell command' },
  ]

  beforeEach(() => {
    // The menu measures the caret and its frame; jsdom does neither.
    if (!('getBoundingClientRect' in Range.prototype)) {
      Object.defineProperty(Range.prototype, 'getBoundingClientRect', {
        configurable: true,
        value: () => ({
          top: 0,
          left: 0,
          right: 0,
          bottom: 0,
          width: 0,
          height: 0,
          x: 0,
          y: 0,
        }),
      })
    }
    if (!('ResizeObserver' in globalThis)) {
      vi.stubGlobal(
        'ResizeObserver',
        class {
          observe() {}
          unobserve() {}
          disconnect() {}
        },
      )
    }
  })

  it('sends only after Enter handlers at NORMAL, where a menu picks its option', async () => {
    const { editor, editable, onSubmit } = await renderComposer()
    const pick = vi.fn(() => true)
    const off = editor.registerCommand(
      KEY_ENTER_COMMAND,
      pick,
      COMMAND_PRIORITY_NORMAL,
    )
    await pressEnter(editable, {})
    off()

    expect(pick).toHaveBeenCalledTimes(1)
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('Enter picks the highlighted @ option instead of sending', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      functionEntries,
      content: () => $paragraph('@sh'),
    })
    await settle()
    await pressEnter(editable, {})
    await settle()

    expect(onSubmit).not.toHaveBeenCalled()
    expect(markdown(editor)).toContain('shell::exec')
  })

  it('Enter still picks when the caret moves from an open / menu to an @ query', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      functionEntries,
      content: () => $paragraph('@sh /co'),
    })
    await settle()
    // One update: the / menu closes as the @ menu opens.
    await act(async () => {
      editor.update(() => $getRoot().getAllTextNodes()[0].select(3, 3), {
        discrete: true,
      })
    })
    await settle()
    await pressEnter(editable, {})
    await settle()

    expect(onSubmit).not.toHaveBeenCalled()
    expect(markdown(editor)).toContain('shell::exec')
  })

  // Prevents: "/side why" typed fast, and Enter does nothing at all.
  it.each(['/co', '@sh'])(
    'Enter sends when the text went on before the %s menu was drawn',
    async (query) => {
      const { editor, editable, onSubmit } = await renderComposer({
        functionEntries,
        content: () => $paragraph('x'),
      })
      await settle()
      const write = (text: string) =>
        editor.update(
          () => {
            $getRoot().clear()
            $paragraph(text)
            $getRoot().selectEnd()
          },
          { discrete: true },
        )
      // One act: React draws nothing in between.
      await act(async () => {
        write(query)
        write(`${query} why`)
      })
      await settle()
      await pressEnter(editable, {})
      expect(onSubmit).toHaveBeenCalledTimes(1)
    },
  )

  describe('text that was not typed', () => {
    const paste = async (editor: LexicalEditor, text: string) => {
      class FakePaste extends Event {
        clipboardData = { getData: () => text, files: [] }
      }
      vi.stubGlobal('ClipboardEvent', FakePaste)
      await act(async () => {
        const event = new FakePaste('paste') as unknown as ClipboardEvent
        editor.dispatchCommand(PASTE_COMMAND, event)
      })
      await settle()
    }
    const listed = () => document.querySelector('[role="option"]') !== null
    const empty = () => $getRoot().append($createParagraphNode())

    const caretAt =
      (from: number, to = from) =>
      () => {
        $getRoot().getAllTextNodes()[0].select(from, to)
      }

    // Prevents: a line from a terminal that ends in "/co", and Enter picks
    // /compact instead of sending it.
    it.each<[string, string, string, (() => void)?, string?]>([
      ['a line', '', 'see src/x.ts and /co'],
      ['a last line', '', 'two lines\n- and /co'],
      ['the word alone', '', '/co'],
      ['a mention', '', 'ask @sh'],
      ['a token before it', '', 'use @fn(a::b) and /co'],
      ['code', '', '```\nls /co\n```'],
      ['behind words', 'hello ', 'see /co'],
      ['the word behind words', 'hello ', '/co'],
      ['between words', 'a  b', 'see /co', caretAt(2), 'a see /co b'],
      ['over words', 'a old b', '/co', caretAt(2, 5), 'a /co b'],
    ])(
      'Enter sends a paste that ends in a search: %s',
      async (_, draft, text, place, all = draft + text) => {
        const { editor, editable, onSubmit } = await renderComposer({
          functionEntries,
          content: draft ? () => $paragraph(draft) : empty,
          place,
        })
        await paste(editor, text)
        expect(listed()).toBe(false)
        await pressEnter(editable, {})
        expect(onSubmit).toHaveBeenCalledTimes(1)
        expect(markdown(editor)).toBe(all)
      },
    )

    it.each(['now /co', 'use @fn(a::b) and /co'])(
      'Enter sends a message loaded back that ends in one: %s',
      async (text) => {
        const { editor, editable, onSubmit } = await renderComposer()
        await act(async () => loadEditorText(editor, text))
        await settle()
        await pressEnter(editable, {})
        expect(onSubmit).toHaveBeenCalledTimes(1)
        expect(markdown(editor)).toBe(text)
      },
    )

    it('stays shut when the caret leaves and comes back, until something is written', async () => {
      const { editor } = await renderComposer({ content: empty })
      const change = async (act_: () => void) => {
        await act(async () => editor.update(act_, { discrete: true }))
        await settle()
      }
      await paste(editor, 'now /co')
      for (const at of [2, 6, 5, 7]) {
        await change(caretAt(at))
        expect(listed()).toBe(false)
      }
      await change(() => $getSelection()?.insertText('m'))
      expect(listed()).toBe(true)
      const node = () => $getRoot().getAllTextNodes()[0]
      await change(() => void node().spliceText(7, 1, '', true))
      expect(listed()).toBe(true)
    })

    it('stays shut in any of several pasted lines', async () => {
      const { editor } = await renderComposer({ content: empty })
      await paste(editor, 'run /co\nthen send\n')
      await act(async () =>
        editor.update(() => void $getRoot().getAllTextNodes()[0].select(7, 7)),
      )
      await settle()
      expect(listed()).toBe(false)
    })

    it('stays shut when a redo brings the paste back', async () => {
      const { editor } = await renderComposer({ content: empty })
      await paste(editor, '/co')
      for (const command of [UNDO_COMMAND, REDO_COMMAND]) {
        await act(async () => {
          editor.dispatchCommand(command, undefined)
        })
        await settle()
      }
      expect(markdown(editor)).toBe('/co')
      expect(listed()).toBe(false)
    })

    // Prevents: a pasted "/" is sent, and a typed one opens no menu then.
    it('opens for the same letter once the box was emptied', async () => {
      const { editor } = await renderComposer({ content: empty })
      await paste(editor, '/')
      expect(listed()).toBe(false)
      await act(async () => {
        editor.dispatchCommand(CLEAR_EDITOR_COMMAND, undefined)
      })
      await settle()
      await act(async () =>
        editor.update(() => $getRoot().selectEnd().insertText('/')),
      )
      await settle()
      expect(listed()).toBe(true)
    })

    // Prevents: only the first line of what a dictation tool wrote stays.
    it.each([
      ['behind a sentence', 'One.', undefined, 'One.First.\n\nSecond.X'],
      ['over words', 'a old b', caretAt(2, 5), 'a First.\n\nSecond.X b'],
    ])('takes several lines in one go %s', async (_, draft, place, all) => {
      const { editor } = await renderComposer({
        content: () => $paragraph(draft),
        place,
      })
      const preventDefault = vi.fn()
      const event = { inputType: 'insertText', data: 'First.\n\nSecond.' }
      await act(async () => {
        editor.dispatchCommand(BEFORE_INPUT_COMMAND, {
          ...event,
          preventDefault,
        } as unknown as InputEvent)
        editor.update(() => $getSelection()?.insertText('X'))
      })
      await settle()
      expect(preventDefault).toHaveBeenCalledOnce()
      expect(markdown(editor)).toBe(all)
    })

    // A tool can replace words the caret isn't at.
    it('puts several lines where the browser says', async () => {
      const { editor } = await renderComposer({
        content: () => $paragraph('a old b'),
        place: caretAt(7),
      })
      const text = document.querySelector('[data-lexical-text]')?.firstChild
      if (!text) throw new Error('no text')
      const range = document.createRange()
      range.setStart(text, 2)
      range.setEnd(text, 5)
      await act(async () => {
        editor.dispatchCommand(BEFORE_INPUT_COMMAND, {
          inputType: 'insertText',
          data: 'New.\nMore.',
          getTargetRanges: () => [range],
          preventDefault: vi.fn(),
        } as unknown as InputEvent)
      })
      await settle()
      expect(markdown(editor)).toBe('a New.\nMore. b')
    })

    // The page isn't drawn anew between the two, and names the old caret.
    it('puts lines behind lines that came in the same moment', async () => {
      const { editor } = await renderComposer({
        content: () => $paragraph('One.'),
      })
      const text = document.querySelector('[data-lexical-text]')?.firstChild
      if (!text) throw new Error('no text')
      const range = document.createRange()
      range.setStart(text, 4)
      await act(async () => {
        for (const data of ['a\nb', 'c\nd']) {
          editor.dispatchCommand(BEFORE_INPUT_COMMAND, {
            inputType: 'insertText',
            data,
            getTargetRanges: () => [range],
            preventDefault: vi.fn(),
          } as unknown as InputEvent)
        }
      })
      await settle()
      expect(markdown(editor)).toBe('One.a\nbc\nd')
    })

    it('stays shut in each line of a reply that is brought back', async () => {
      const { editor } = await renderComposer({ content: empty })
      await act(async () => {
        for (const line of ['Run this:', '/co', 'then go on'])
          insertIntoComposer(line, { focus: false })
      })
      await act(async () =>
        editor.update(() => {
          $getRoot().getAllTextNodes()[1].select(3, 3)
        }),
      )
      await settle()
      expect(listed()).toBe(false)
    })

    it('leaves a search open that the person began', async () => {
      const { editor } = await renderComposer({
        content: () => $paragraph('/'),
      })
      await settle()
      expect(listed()).toBe(true)
      await act(async () =>
        insertIntoComposer('see src/x.ts', { focus: false }),
      )
      await settle()
      // jsdom loses the caret of a box that has no focus.
      await act(async () => editor.update(caretAt(1)))
      await settle()
      expect(markdown(editor)).toContain('src/x.ts')
      expect(listed()).toBe(true)
    })

    it.each([
      ['a line', {}],
      ['a line that leaves the caret alone', { focus: false }],
      ['words for the last line', { inline: true }],
    ])('stays shut for %s that a page hands over', async (_, how) => {
      const { editor } = await renderComposer({ content: empty })
      await act(async () => insertIntoComposer('/co', how))
      await act(async () =>
        editor.update(() => {
          $getRoot().getAllTextNodes()[0].select(3, 3)
        }),
      )
      await settle()
      expect(listed()).toBe(false)
    })

    it.each([
      ['/', 'co'],
      ['@', 'shell'],
    ])(
      'goes on with the search %s when its rest is pasted',
      async (sign, text) => {
        const { editor } = await renderComposer({
          functionEntries,
          content: () => $paragraph(sign),
        })
        await settle()
        await paste(editor, text)
        expect(listed()).toBe(true)
      },
    )
  })

  it('the / menu offers /compact, and Enter picks it', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => $paragraph('/comp'),
    })
    await settle()
    expect(document.body.textContent).toContain('summarise this session')
    await pressEnter(editable, {})
    await settle()

    expect(onSubmit).not.toHaveBeenCalled()
    expect(markdown(editor)).toContain('/compact')
  })

  it('a chat whose harness cannot compact gets no /compact, and Enter sends (chat harnesses D10)', async () => {
    const { editable, onSubmit } = await renderComposer({
      slashCompact: false,
      content: () => $paragraph('/comp'),
    })
    await settle()
    expect(document.body.textContent).not.toContain('summarise this session')
    await pressEnter(editable, {})

    expect(onSubmit).toHaveBeenCalledTimes(1)
  })

  describe("another harness's / menu", () => {
    beforeEach(() => {
      harnessCommands.mockReset()
      harnessCommands.mockResolvedValue([
        { command: '/review', description: 'Review the changes', text: true },
        { command: '/compact', description: 'the agent compacts', text: true },
      ])
    })

    it("lists the harness's commands, and a pick is plain text", async () => {
      const { editor, editable, onSubmit } = await renderComposer({
        slashHarness: 'acp-codex',
        slashCompact: false,
        content: () => $paragraph('/rev'),
      })
      await settle()
      expect(harnessCommands).toHaveBeenCalledWith('acp-codex')
      expect(document.body.textContent).toContain('Review the changes')
      await pressEnter(editable, {})
      await settle()

      expect(onSubmit).not.toHaveBeenCalled()
      expect(markdown(editor).trim()).toBe('/review')
      const types = editor.getEditorState().read(() =>
        $getRoot()
          .getAllTextNodes()
          .map((n) => n.getType()),
      )
      expect(types).not.toContain('slash-command')
    })

    it("offers the agent's own /compact where iii's is not", async () => {
      await renderComposer({
        slashHarness: 'acp-opencode',
        slashCompact: false,
        content: () => $paragraph('/comp'),
      })
      await settle()
      expect(document.body.textContent).toContain('the agent compacts')
      expect(document.body.textContent).not.toContain('summarise this session')
    })

    it('a / that matches none of them sends on Enter', async () => {
      const { editable, onSubmit } = await renderComposer({
        slashHarness: 'acp-codex',
        slashCompact: false,
        content: () => $paragraph('/zzz'),
      })
      await settle()
      await pressEnter(editable, {})

      expect(onSubmit).toHaveBeenCalledTimes(1)
    })

    it('leaves the skills another composer offered expandable', async () => {
      setDynamicSlashEntries([{ command: '/skill:foo', description: 'Foo' }])
      await renderComposer({
        slashHarness: 'acp-opencode',
        content: () => $paragraph('/rev'),
      })
      await settle()
      expect(document.body.textContent).toContain('Review the changes')

      const [expansion] = await expandSlashInvocations(
        '/skill:foo do x',
        new Set(['foo']),
      )
      expect(expansion?.status).toBe('attached')
      setDynamicSlashEntries(null)
    })

    it('an iii chat never asks a harness', async () => {
      await renderComposer({
        slashHarness: 'iii',
        content: () => $paragraph('/comp'),
      })
      await settle()
      expect(document.body.textContent).toContain('summarise this session')
      expect(harnessCommands).not.toHaveBeenCalled()
    })
  })

  it('Enter sends an @ query that matches nothing', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      functionEntries,
      content: () => $paragraph('thanks @zzz'),
    })
    await settle()
    const event = await pressEnter(editable, {})

    expect(onSubmit).toHaveBeenCalledTimes(1)
    expect(event.defaultPrevented).toBe(true)
    expect(markdown(editor)).toBe('thanks @zzz')
  })
})

// A code block that ends the draft: Down on its last line steps out of it.
describe('arrow down out of a trailing code block', () => {
  function $code(...lines: string[]) {
    const code = $createCodeNode()
    lines.forEach((line, i) => {
      if (i > 0) code.append($createLineBreakNode())
      code.append($createTextNode(line))
    })
    $getRoot().append(code)
  }

  it('adds a paragraph after the block and moves the caret there', async () => {
    const { editor, editable } = await renderComposer({
      content: () => $code('let a', 'let b'),
    })
    const event = await pressKey(editable, 'ArrowDown')

    expect(event.defaultPrevented).toBe(true)
    editor.getEditorState().read(() => {
      const [code, after] = $getRoot().getChildren()
      expect($isCodeNode(code)).toBe(true)
      expect($isParagraphNode(after)).toBe(true)
      const selection = $getSelection()
      expect(
        $isRangeSelection(selection) &&
          selection.anchor.getNode().is(after as ElementNode),
      ).toBe(true)
    })
    expect(markdown(editor)).toBe('```\nlet a\nlet b\n```\n')
  })

  it('leaves Down alone on an earlier line of the block', async () => {
    const { editor, editable } = await renderComposer({
      content: () => $code('let a', 'let b'),
      place: () => {
        const first = $getRoot().getAllTextNodes()[0]
        first.select(first.getTextContentSize(), first.getTextContentSize())
      },
    })
    const event = await pressKey(editable, 'ArrowDown')

    expect(event.defaultPrevented).toBe(false)
    expect(markdown(editor)).toBe('```\nlet a\nlet b\n```')
  })

  it('leaves Down alone when something follows the block', async () => {
    const { editor, editable } = await renderComposer({
      content: () => {
        $code('let a')
        const paragraph = $createParagraphNode()
        paragraph.append($createTextNode('after'))
        $getRoot().append(paragraph)
      },
      place: () => $getRoot().getFirstChild()?.selectEnd(),
    })
    const event = await pressKey(editable, 'ArrowDown')

    expect(event.defaultPrevented).toBe(false)
    expect(markdown(editor)).toBe('```\nlet a\n```\nafter')
  })

  it('lets a pristine draft browse the queue first', async () => {
    const onHistoryNav = vi.fn(() => 'queued message')
    const { editor, editable } = await renderComposer({
      content: () => $code('let a'),
      onHistoryNav,
    })
    await pressKey(editable, 'ArrowDown')

    expect(onHistoryNav).toHaveBeenCalledWith('down')
    expect(markdown(editor)).toBe('queued message')
  })
})

// The WYSIWYG blocks: what the editor holds is what the message will render.
// Shift+Enter inside them is structure; Enter sends from them too.
describe('composer markdown blocks', () => {
  function $bulletList(...items: string[]) {
    const list = $createListNode('bullet')
    for (const text of items) {
      const item = $createListItemNode()
      if (text.length > 0) item.append($createTextNode(text))
      list.append(item)
    }
    $getRoot().append(list)
  }

  it('reports the draft as composer markdown on change', async () => {
    const { editor, onChange } = await renderComposer({ content: () => {} })
    await act(async () =>
      editor.update(() => {
        $getRoot().clear()
        $bulletList('one', 'two')
        const code = $createCodeNode('ts')
        code.append(
          $createTextNode('const a = 1'),
          $createLineBreakNode(),
          $createTextNode('const b = 2'),
        )
        $getRoot().append(code)
      }),
    )

    expect(onChange).toHaveBeenLastCalledWith(
      '- one\n- two\n\n```ts\nconst a = 1\nconst b = 2\n```',
    )
  })

  it.each([
    ['Enter', {}],
    ['Cmd+Enter', { metaKey: true }],
  ] as const)('%s sends from inside a list', async (_, modifiers) => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => $bulletList('one'),
    })
    const event = await pressEnter(editable, modifiers)

    expect(onSubmit).toHaveBeenCalledTimes(1)
    expect(event.defaultPrevented).toBe(true)
    expect(markdown(editor)).toBe('- one')
  })

  it('Shift+Enter inside a list item starts the next item instead of sending', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => $bulletList('one'),
    })
    await pressEnter(editable, { shiftKey: true })

    expect(onSubmit).not.toHaveBeenCalled()
    editor.getEditorState().read(() => {
      const list = $getRoot().getFirstChild()
      expect($isListNode(list) && list.getChildrenSize()).toBe(2)
    })
  })

  it('Shift+Enter on an empty list item leaves the list', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => $bulletList('one', ''),
    })
    await pressEnter(editable, { shiftKey: true })

    expect(onSubmit).not.toHaveBeenCalled()
    editor.getEditorState().read(() => {
      const [list, after] = $getRoot().getChildren()
      expect($isListNode(list) && list.getChildrenSize()).toBe(1)
      expect($isParagraphNode(after)).toBe(true)
    })
    expect(markdown(editor)).toBe('- one\n')
  })

  it('Shift+Enter inside a code block adds a line instead of sending', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => {
        const code = $createCodeNode()
        code.append($createTextNode('let a'))
        $getRoot().append(code)
      },
    })
    await pressEnter(editable, { shiftKey: true })

    expect(onSubmit).not.toHaveBeenCalled()
    expect(markdown(editor)).toBe('```\nlet a\n\n```')
  })

  it('Shift+Enter after prose starts a line where a fence still opens a code block', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => $paragraph('look:'),
    })
    await pressEnter(editable, { shiftKey: true })
    await act(async () => {
      editor.update(
        () => {
          const selection = $getSelection()
          if ($isRangeSelection(selection)) selection.insertText('```ts')
        },
        { discrete: true },
      )
    })
    await pressEnter(editable, { shiftKey: true })

    expect(onSubmit).not.toHaveBeenCalled()
    editor.getEditorState().read(() => {
      const [first, second] = $getRoot().getChildren()
      expect($isParagraphNode(first)).toBe(true)
      expect($isCodeNode(second) && second.getLanguage()).toBe('ts')
    })
    expect(markdown(editor)).toBe('look:\n```ts\n```')
  })

  it('Enter on a ``` line sends it as typed', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => {
        const paragraph = $createParagraphNode()
        paragraph.append($createTextNode('```py'))
        $getRoot().append(paragraph)
      },
    })
    await pressEnter(editable, {})

    expect(onSubmit).toHaveBeenCalledTimes(1)
    editor.getEditorState().read(() => {
      expect($isParagraphNode($getRoot().getFirstChild())).toBe(true)
    })
  })

  it('``` and Shift+Enter open a code block with the language instead of sending', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => {
        const paragraph = $createParagraphNode()
        paragraph.append($createTextNode('```py'))
        $getRoot().append(paragraph)
      },
    })
    const event = await pressEnter(editable, { shiftKey: true })

    expect(onSubmit).not.toHaveBeenCalled()
    expect(event.defaultPrevented).toBe(true)
    editor.getEditorState().read(() => {
      const code = $getRoot().getFirstChild()
      expect($isCodeNode(code) && code.getLanguage()).toBe('py')
    })
    expect(markdown(editor)).toBe('```py\n```')
  })

  it.each([
    ['Enter', {}],
    ['Cmd+Enter', { metaKey: true }],
  ] as const)('%s sends from inside a code block', async (_, modifiers) => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => {
        const code = $createCodeNode()
        code.append($createTextNode('let a'))
        $getRoot().append(code)
      },
    })
    const event = await pressEnter(editable, modifiers)

    expect(onSubmit).toHaveBeenCalledTimes(1)
    expect(event.defaultPrevented).toBe(true)
    expect(markdown(editor)).toBe('```\nlet a\n```')
  })

  it('a new code line keeps the indentation of the line above', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => {
        const code = $createCodeNode()
        code.append(
          $createTextNode('fn main() {'),
          $createLineBreakNode(),
          $createTextNode('    let a'),
        )
        $getRoot().append(code)
      },
    })
    await pressEnter(editable, { shiftKey: true })

    expect(onSubmit).not.toHaveBeenCalled()
    expect(markdown(editor)).toBe('```\nfn main() {\n    let a\n    \n```')
  })

  it('Shift+Enter on a second blank line leaves the code block', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => {
        const code = $createCodeNode()
        code.append(
          $createTextNode('done'),
          $createLineBreakNode(),
          $createLineBreakNode(),
        )
        $getRoot().append(code)
      },
    })
    await pressEnter(editable, { shiftKey: true })

    expect(onSubmit).not.toHaveBeenCalled()
    editor.getEditorState().read(() => {
      const [code, after] = $getRoot().getChildren()
      expect($isCodeNode(code) && code.getTextContent()).toBe('done')
      expect($isParagraphNode(after)).toBe(true)
    })
    expect(markdown(editor)).toBe('```\ndone\n```\n')
  })

  it('leaves the code block from two indented blank lines, dropping them', async () => {
    const { editor, editable, onSubmit } = await renderComposer({
      content: () => {
        const code = $createCodeNode()
        code.append(
          $createTextNode('  return a'),
          $createLineBreakNode(),
          $createTextNode('  '),
          $createLineBreakNode(),
          $createTextNode('  '),
        )
        $getRoot().append(code)
      },
    })
    await pressEnter(editable, { shiftKey: true })

    expect(onSubmit).not.toHaveBeenCalled()
    expect(markdown(editor)).toBe('```\n  return a\n```\n')
  })

  it('a nested list item exports under its parent marker', async () => {
    const { editor } = await renderComposer({
      content: () => {
        const list = $createListNode('number')
        const first = $createListItemNode()
        first.append($createTextNode('one'))
        const nested = $createListNode('bullet')
        const inner = $createListItemNode()
        inner.append($createTextNode('detail'))
        nested.append(inner)
        const wrapper = $createListItemNode()
        wrapper.append(nested)
        list.append(first, wrapper)
        $getRoot().append(list)
      },
    })
    editor.getEditorState().read(() => {
      const list = $getRoot().getFirstChild()
      expect(
        $isListNode(list) &&
          list.getChildren().every((item) => $isListItemNode(item)),
      ).toBe(true)
    })
    expect(markdown(editor)).toBe('1. one\n   - detail')
  })
})
