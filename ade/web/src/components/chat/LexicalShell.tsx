import { $createCodeNode, $isCodeNode } from '@lexical/code-core'
import { $isListItemNode, $isListNode, type ListItemNode } from '@lexical/list'
import { AutoFocusPlugin } from '@lexical/react/LexicalAutoFocusPlugin'
import { ClearEditorPlugin } from '@lexical/react/LexicalClearEditorPlugin'
import { LexicalComposer } from '@lexical/react/LexicalComposer'
import { useLexicalComposerContext } from '@lexical/react/LexicalComposerContext'
import { ContentEditable } from '@lexical/react/LexicalContentEditable'
import { EditorRefPlugin } from '@lexical/react/LexicalEditorRefPlugin'
import { LexicalErrorBoundary } from '@lexical/react/LexicalErrorBoundary'
import { HistoryPlugin } from '@lexical/react/LexicalHistoryPlugin'
import { ListPlugin } from '@lexical/react/LexicalListPlugin'
import { MarkdownShortcutPlugin } from '@lexical/react/LexicalMarkdownShortcutPlugin'
import { RichTextPlugin } from '@lexical/react/LexicalRichTextPlugin'
import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $getSelection,
  $isParagraphNode,
  $isRangeSelection,
  $isRootNode,
  BEFORE_INPUT_COMMAND,
  CLEAR_EDITOR_COMMAND,
  CLEAR_HISTORY_COMMAND,
  COMMAND_PRIORITY_BEFORE_LOW,
  COMMAND_PRIORITY_CRITICAL,
  COMMAND_PRIORITY_HIGH,
  COMMAND_PRIORITY_LOW,
  type EditorState,
  type ElementNode,
  HISTORY_MERGE_TAG,
  INDENT_CONTENT_COMMAND,
  INSERT_PARAGRAPH_COMMAND,
  INSERT_TAB_COMMAND,
  isDOMNode,
  isSelectionCapturedInDecoratorInput,
  KEY_ARROW_DOWN_COMMAND,
  KEY_ARROW_UP_COMMAND,
  KEY_BACKSPACE_COMMAND,
  KEY_ENTER_COMMAND,
  KEY_TAB_COMMAND,
  type LexicalEditor,
  OUTDENT_CONTENT_COMMAND,
  PASTE_COMMAND,
} from 'lexical'
import {
  type RefObject,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
} from 'react'
import { onComposerFocusRequest, onComposerInsert } from '@/lib/composer-insert'
import type { FileMentionRef } from '@/lib/file-mention-token'
import type { FileSearchFn } from '@/lib/file-search'
import type { FunctionEntry } from '@/lib/functions'
import type { MentionSearchContext } from '@/lib/mentions/types'
import { isNewLineEvent, isSendEvent, useSendKey } from '@/lib/send-key'
import { WORKSPACE_KEYS_WHILE_SEARCHING } from '@/lib/workspace-keys'
import {
  type ComposerEditorSize,
  classifyComposerResize,
} from './composer-resize'
import { AttachmentNode } from './lexical/AttachmentNode'
import { $insertCodeLine, $isOnLastCodeLine } from './lexical/code-block'
import {
  $composerNodesFromMarkdown,
  $exportComposerMarkdown,
  $fillComposerMarkdown,
  $getComposerContainer,
  COMPOSER_MARKDOWN_NODES,
  COMPOSER_SHORTCUT_TRANSFORMERS,
  FENCE_ONLY_LINE,
  looksLikeComposerMarkdown,
} from './lexical/composer-markdown'
import { FileMentionNode } from './lexical/FileMentionNode'
import { FileMentionsPlugin } from './lexical/FileMentionsPlugin'
import { FileMentionTransformPlugin } from './lexical/FileMentionTransformPlugin'
import { FunctionMentionNode } from './lexical/FunctionMentionNode'
import { FunctionMentionTransformPlugin } from './lexical/FunctionMentionTransformPlugin'
import { MentionsPlugin } from './lexical/MentionsPlugin'
import { ComposerMentionContext } from './lexical/mention-context'
import { PillArrowNavPlugin } from './lexical/PillArrowNavPlugin'
import { $attachmentIdsInDraft } from './lexical/paste-prompt'
import { $opensNoMenu } from './lexical/pasted-trigger'
import { SlashCommandNode } from './lexical/SlashCommandNode'
import { SlashCommandsPlugin } from './lexical/SlashCommandsPlugin'
import { SlashCommandTransformPlugin } from './lexical/SlashCommandTransformPlugin'
import { WorkerMentionNode } from './lexical/WorkerMentionNode'
import { WorkerMentionTransformPlugin } from './lexical/WorkerMentionTransformPlugin'

interface LexicalShellProps {
  lexicalEditorRef?: RefObject<LexicalEditor | null>
  onChange: (text: string) => void
  /** Called on the chosen send key (see `lib/send-key`); the send button is
 the other way in. */
  onSubmit: () => void
  placeholder?: string
  /**
   * The textbox's accessible name (default `message composer`); its
   * placeholder is exposed as `aria-placeholder` either way. A side chat's
   * composer is named by its placeholder, "Ask aside…".
   */
  ariaLabel?: string
  disabled?: boolean
  /** Put the caret in the editor on mount. Off by default. */
  autoFocus?: boolean
  /** Offer `/compact` in the `/` menu; false when the chat's harness cannot compact. */
  slashCompact?: boolean
  /** The chat's harness: one other than iii fills the `/` menu with its own commands. */
  slashHarness?: string
  /**
   * Take inserts and focus requests from other surfaces (on by default). A
   * second composer on screen, such as a side chat's, turns it off so a pick
   * or a file reference lands in the main chat only.
   */
  externalInput?: boolean
  /** The composer's address on the insert bus: only inserts and focus
 requests sent to it land here. */
  composerId?: string
}

const baseConfig = {
  namespace: 'iii-chat',
  /* Only the WYSIWYG blocks get classes (styled in index.css next to
     `.composer-editor`); the surface itself inherits Inter from <body>. */
  theme: {
    code: 'composer-code',
    list: {
      listitem: 'composer-li',
      nested: { listitem: 'composer-li-nested' },
      ol: 'composer-ol',
      ul: 'composer-ul',
    },
    text: { code: 'composer-inline-code' },
  },
  /* Decorator nodes must be registered up-front so importJSON/restore work. */
  nodes: [
    FunctionMentionNode,
    FileMentionNode,
    SlashCommandNode,
    WorkerMentionNode,
    AttachmentNode,
    ...COMPOSER_MARKDOWN_NODES,
  ],
  onError(error: Error) {
    console.error(error)
  },
}

/**
 * Lifts the editor text out on every change, as composer markdown (see
 * `lexical/composer-markdown`): lists and code blocks come out as the
 * markdown the message renders from, prose comes out verbatim.
 */
function ChangePlugin({
  isFilled,
  onChange,
}: {
  /** The editor starts with a draft, which the parent has. */
  isFilled: boolean
  onChange: (text: string) => void
}) {
  const [editor] = useLexicalComposerContext()
  /** The text the parent knows of: what the editor was filled with, then what
      was reported. `null` until it is filled. */
  const knownRef = useRef<string | null>(isFilled ? null : '')
  /** Emptied since. The same words can be in it again in one go with that, and
      they are new ones. */
  const isClearedRef = useRef(false)
  useLayoutEffect(
    () =>
      editor.registerCommand(
        CLEAR_EDITOR_COMMAND,
        () => {
          isClearedRef.current = true
          return false
        },
        COMMAND_PRIORITY_CRITICAL,
      ),
    [editor],
  )
  // Lexical's OnChangePlugin leaves out the first change of an editor nobody
  // has been in yet, which is what an insert on a phone is.
  useLayoutEffect(() => {
    const textOf = (state: EditorState) =>
      state.read(() => $exportComposerMarkdown())
    // It can be filled before anybody listens.
    knownRef.current ??= textOf(editor.getEditorState()) || null
    return editor.registerUpdateListener(({ editorState, tags }) => {
      const text = textOf(editorState)
      if (tags.has(HISTORY_MERGE_TAG)) {
        // The first is the filling. A later one is reported with the next.
        knownRef.current ??= text
        return
      }
      // Only the caret moved, or the editor got the focus.
      if (!isClearedRef.current && text === (knownRef.current ?? '')) return
      isClearedRef.current = false
      knownRef.current = text
      onChange(text)
    })
  }, [editor, onChange])
  return null
}

/**
 * The send key sends from anywhere in the draft, structure or not; which key
 * that is, and so which one breaks the line, is the Settings choice (see
 * `lib/send-key`: Enter by default, with Shift+Enter the new line; ⌘↵, ⌥↵
 * or Shift+Enter instead, with a bare Enter the new line). ⌘↵ always sends.
 *
 * The message is markdown with lists and code blocks, so the new-line key
 * makes the new line the caret's block expects. In order: "```" alone on a
 * paragraph opens a code block; inside a code block, the next line (a second
 * blank line at the end leaves the block — see `$insertCodeLine`); inside a
 * list, the next item (ListPlugin; on an empty item it leaves the list); in
 * prose, a new paragraph, a line of its own, so "- " or "```" typed on it
 * still start a block. Any other chord (Alt+Enter when it isn't the send
 * key, Ctrl+Enter on a Mac)
 * stays Lexical's default rather than sending by accident. Every newline
 * shape exports as one `\n`.
 *
 * Priorities: a typeahead menu consumes Enter at NORMAL to pick its option,
 * so it always runs first. Sending listens at the front of LOW
 * (BEFORE_LOW): after the typeahead, but ahead of MarkdownShortcutPlugin's
 * own LOW Enter handler, which would turn a "```" line into a code block
 * instead. Both handlers also stand aside while `menuOpenRef` says a menu
 * shows options — the new-line one swallows Enter (return true) so it
 * can't fall through to RichTextPlugin's KEY_ENTER_COMMAND at EDITOR
 * priority — the safety net for the brief window where the menu shows but
 * the typeahead's Enter handler isn't (yet) consuming.
 */
function ComposerEnterPlugin({
  onSubmit,
  menuOpenRef,
}: {
  onSubmit: () => void
  menuOpenRef: React.MutableRefObject<boolean>
}) {
  const [editor] = useLexicalComposerContext()
  const sendKey = useSendKey()
  useEffect(() => {
    const offSend = editor.registerCommand(
      KEY_ENTER_COMMAND,
      (event) => {
        if (!event) return false
        // The Enter that confirms an IME candidate belongs to the IME
        // (desktop Safari fires it after compositionend): neither send nor
        // break the line.
        if (event.isComposing || event.keyCode === 229) return true
        if (menuOpenRef.current) return false
        if (!isSendEvent(sendKey, event)) return false
        event.preventDefault()
        onSubmit()
        return true
      },
      COMMAND_PRIORITY_BEFORE_LOW,
    )
    const offNewLine = editor.registerCommand(
      KEY_ENTER_COMMAND,
      (event) => {
        if (menuOpenRef.current) {
          event?.preventDefault()
          return true
        }
        if (!event || !isNewLineEvent(sendKey, event)) return false
        const selection = $getSelection()
        if (!$isRangeSelection(selection)) return false
        // Opening a fence and adding a code line are caret operations; with a
        // range selected they fall through to Lexical's default.
        const collapsed = selection.isCollapsed()
        const anchor = selection.anchor.getNode()
        const block = anchor.getTopLevelElement()
        if (collapsed && $isParagraphNode(block)) {
          const fence = block.getTextContent().match(FENCE_ONLY_LINE)
          if (fence) {
            event.preventDefault()
            const code = $createCodeNode(fence[2] || undefined)
            block.replace(code)
            code.select()
            return true
          }
        }
        const container = $getComposerContainer(anchor)
        if ($isCodeNode(container)) {
          if (!collapsed) return false
          event.preventDefault()
          $insertCodeLine(container, selection)
          return true
        }
        // A blank item ending a list: out of the list in one go, from any
        // depth (ListPlugin would lift it one level per press).
        if (
          collapsed &&
          $isListItemNode(container) &&
          $isBlankItem(container) &&
          $endsList(container)
        ) {
          event.preventDefault()
          return $leaveList(container)
        }
        // A list item or prose: the paragraph command. ListPlugin starts the
        // next item or leaves the list; prose gets a paragraph of its own
        // (RichTextPlugin's line break would stay in the same one, where no
        // "- " or "```" typed after it could start a block).
        event.preventDefault()
        return editor.dispatchCommand(INSERT_PARAGRAPH_COMMAND, undefined)
      },
      COMMAND_PRIORITY_LOW,
    )
    return () => {
      offSend()
      offNewLine()
    }
  }, [editor, onSubmit, menuOpenRef, sendKey])
  return null
}

/** An item with nothing in it but the caret. */
function $isBlankItem(item: ListItemNode): boolean {
  return (
    item.getTextContent().trim().length === 0 &&
    !$isListNode(item.getFirstChild())
  )
}

/** The item ends the whole list: nothing follows it at any level. */
function $endsList(item: ListItemNode): boolean {
  let node: ElementNode | null = item
  while (node && !$isListNode(node.getParent()?.getParent() ?? null)) {
    if (node.getNextSibling() !== null) return false
    node = node.getParent()
    if (!node || !$isListNode(node)) return node === null
    node = node.getParent()
    if (!$isListItemNode(node)) return true
  }
  return node?.getNextSibling() === null
}

/**
 * Leave the list: the blank item at its end goes (with any nested wrapper it
 * emptied), and the caret lands on a fresh paragraph after the list. One
 * key, from any depth; Lexical's own exit climbs one level per press.
 */
function $leaveList(item: ListItemNode): boolean {
  const top = item.getTopLevelElement()
  if (!$isListNode(top)) return false
  const paragraph = $createParagraphNode()
  top.insertAfter(paragraph)
  let node: ElementNode = item
  for (;;) {
    const list = node.getParent()
    node.remove()
    if (!$isListNode(list) || list.getChildrenSize() > 0) break
    const wrapper = list.getParent()
    list.remove()
    if (!$isListItemNode(wrapper) || wrapper.getChildrenSize() > 0) break
    node = wrapper
  }
  if (top.isAttached() && top.getChildrenSize() === 0) top.remove()
  paragraph.select()
  return true
}

/**
 * A newline or Backspace on a blank item at the end of a list leaves the
 * list, however deep the item sat. Backspace at the start of a blank item
 * elsewhere lifts it one level, as Shift+Tab does.
 */
function ComposerListExitPlugin() {
  const [editor] = useLexicalComposerContext()
  useEffect(() => {
    return editor.registerCommand(
      KEY_BACKSPACE_COMMAND,
      (event) => {
        const selection = $getSelection()
        if (!$isRangeSelection(selection) || !selection.isCollapsed())
          return false
        if (selection.anchor.offset !== 0) return false
        const container = $getComposerContainer(selection.anchor.getNode())
        if (!$isListItemNode(container) || !$isBlankItem(container))
          return false
        event.preventDefault()
        if ($endsList(container)) return $leaveList(container)
        return editor.dispatchCommand(OUTDENT_CONTENT_COMMAND, undefined)
      },
      COMMAND_PRIORITY_LOW,
    )
  }, [editor])
  return null
}

/**
 * Tab inside a list nests the item under the one above (Shift+Tab lifts it
 * back out); inside a code block it inserts a tab. Anywhere else the key
 * keeps its meaning — moving focus — so the composer is never a keyboard
 * trap. LOW priority: an open typeahead takes Tab first to pick its option.
 */
function ComposerTabPlugin() {
  const [editor] = useLexicalComposerContext()
  useEffect(() => {
    return editor.registerCommand(
      KEY_TAB_COMMAND,
      (event) => {
        const selection = $getSelection()
        if (!$isRangeSelection(selection)) return false
        const container = $getComposerContainer(selection.anchor.getNode())
        if ($isListItemNode(container)) {
          event.preventDefault()
          if (event.shiftKey) {
            return editor.dispatchCommand(OUTDENT_CONTENT_COMMAND, undefined)
          }
          // Nesting needs an item above to nest under; the first stays put.
          if (container.getPreviousSibling() === null) return true
          return editor.dispatchCommand(INDENT_CONTENT_COMMAND, undefined)
        }
        if ($isCodeNode(container) && !event.shiftKey) {
          event.preventDefault()
          return editor.dispatchCommand(INSERT_TAB_COMMAND, undefined)
        }
        return false
      },
      COMMAND_PRIORITY_LOW,
    )
  }, [editor])
  return null
}

/**
 * A dictation tool can insert several lines as if they were typed. Left to the
 * browser, Lexical takes in the first one and drops the rest.
 */
function ComposerLinesPlugin() {
  const [editor] = useLexicalComposerContext()
  useEffect(() => {
    return editor.registerCommand(
      BEFORE_INPUT_COMMAND,
      (event) => {
        const { inputType, data } = event
        if (inputType !== 'insertText' || editor.isComposing()) return false
        if (!data || !/[\r\n]/.test(data)) return false
        // Lexical knows these two.
        if (data === '\n' || data === '\n\n') return false
        const selection = $getSelection()
        if (!$isRangeSelection(selection)) return false
        // It can be meant for other words than the ones the caret is at. Behind
        // a change that isn't drawn yet the browser still names the old place.
        const [range] = event.getTargetRanges?.() ?? []
        const isDrawn =
          !selection.dirty && !$isRootNode(selection.anchor.getNode())
        if (range && isDrawn && selection.isCollapsed())
          selection.applyDOMRange(range)
        event.preventDefault()
        selection.insertRawText(data.replace(/\r\n?/g, '\n'))
        return true
      },
      COMMAND_PRIORITY_HIGH,
    )
  }, [editor])
  return null
}

/**
 * Paste is text, never rich HTML: bold or a heading copied from a web page
 * would show in the editor and vanish from the message. Text dropped on an
 * empty line is read as composer markdown, so a prompt pasted whole shows
 * its lists and code blocks; anywhere else it is inserted literally (into
 * a code block, line by line). HIGH priority, ahead of RichTextPlugin's
 * HTML-aware paste.
 */
function ComposerPastePlugin() {
  const [editor] = useLexicalComposerContext()
  useEffect(() => {
    return editor.registerCommand(
      PASTE_COMMAND,
      (event) => {
        if (!(event instanceof ClipboardEvent) || !event.clipboardData) {
          return false
        }
        if (
          isDOMNode(event.target) &&
          isSelectionCapturedInDecoratorInput(event.target)
        ) {
          return false
        }
        const text = event.clipboardData.getData('text/plain')
        if (text.length === 0) return false
        const selection = $getSelection()
        if (!$isRangeSelection(selection)) return false
        event.preventDefault()
        const block = selection.anchor.getNode().getTopLevelElement()
        if (
          $isParagraphNode(block) &&
          block.getTextContent().length === 0 &&
          looksLikeComposerMarkdown(text)
        ) {
          let last: ElementNode = block
          for (const node of $composerNodesFromMarkdown(text)) {
            last.insertAfter(node)
            last = node
          }
          block.remove()
          last.selectEnd()
          $opensNoMenu(text)
          return true
        }
        selection.insertRawText(text)
        $opensNoMenu(text)
        return true
      },
      COMMAND_PRIORITY_HIGH,
    )
  }, [editor])
  return null
}

/** Replace the whole editor with `text` (empty string clears it), caret at end.
 *  An undo doesn't bring back what was in it: that is another message. */
export function loadEditorText(editor: LexicalEditor, text: string) {
  editor.update(() => {
    $fillComposerMarkdown(text)
    $getRoot().getLastChild()?.selectEnd()
    $opensNoMenu(text)
  })
  editor.dispatchCommand(CLEAR_HISTORY_COMMAND, undefined)
}

/**
 * Up / Down browse a message history (the queued messages — "↑ to edit,
 * ↓ to cycle"). `onNav(direction)` owns the cursor and the pristine-gate
 * (it only navigates when the editor hasn't been edited, so in-progress text
 * and caret moves within a real edit are never clobbered); it returns the
 * text to load ('' clears back to a live draft) or null to let the arrow do
 * its normal caret move. Defers to an open typeahead (which owns Up/Down for
 * option navigation).
 */
function HistoryNavPlugin({
  onNav,
  menuOpenRef,
}: {
  onNav?: (direction: 'up' | 'down') => string | null
  menuOpenRef: React.MutableRefObject<boolean>
}) {
  const [editor] = useLexicalComposerContext()
  useEffect(() => {
    if (!onNav) return
    const handler = (direction: 'up' | 'down') => (event: KeyboardEvent) => {
      if (menuOpenRef.current) return false
      const text = onNav(direction)
      if (text === null) return false
      event?.preventDefault()
      loadEditorText(editor, text)
      return true
    }
    const offUp = editor.registerCommand(
      KEY_ARROW_UP_COMMAND,
      handler('up'),
      COMMAND_PRIORITY_LOW,
    )
    const offDown = editor.registerCommand(
      KEY_ARROW_DOWN_COMMAND,
      handler('down'),
      COMMAND_PRIORITY_LOW,
    )
    return () => {
      offUp()
      offDown()
    }
  }, [editor, onNav, menuOpenRef])
  return null
}

/**
 * Down on the last line of a code block that ends the draft steps out into
 * a fresh paragraph after it. The block is usually the last thing typed,
 * and short of this the only ways out are three new lines or the mouse.
 * LOW priority, mounted right after HistoryNavPlugin so it registers after
 * it: on a pristine draft the queue still browses first, and this runs only
 * once the arrow has nowhere else to go.
 */
function ArrowOutOfCodePlugin({
  menuOpenRef,
}: {
  menuOpenRef: React.MutableRefObject<boolean>
}) {
  const [editor] = useLexicalComposerContext()
  useEffect(() => {
    return editor.registerCommand(
      KEY_ARROW_DOWN_COMMAND,
      (event) => {
        if (menuOpenRef.current) return false
        const selection = $getSelection()
        if (!$isRangeSelection(selection) || !selection.isCollapsed()) {
          return false
        }
        const code = $getComposerContainer(selection.anchor.getNode())
        if (!$isCodeNode(code) || code.getNextSibling() !== null) return false
        if (!$isOnLastCodeLine(code, selection.anchor)) return false
        event.preventDefault()
        const paragraph = $createParagraphNode()
        code.insertAfter(paragraph)
        paragraph.select()
        return true
      },
      COMMAND_PRIORITY_LOW,
    )
  }, [editor, menuOpenRef])
  return null
}

/** Empties the editor. Nothing of what was in it comes back with an undo: the
 *  history's own listener never hears of a clear. */
export function clearEditor(editor: LexicalEditor | null): void {
  editor?.dispatchCommand(CLEAR_EDITOR_COMMAND, undefined)
  editor?.dispatchCommand(CLEAR_HISTORY_COMMAND, undefined)
}

/**
 * Drains the composer-insert bus (see `lib/composer-insert`) into the
 * editor. A block insert is appended as its own paragraph with the caret at
 * the end, so a picked browser element lands ready to send or annotate
 * (replacing the content when the draft is only whitespace, to avoid a
 * leading blank line). An inline insert — a file reference from the shell,
 * say — goes at the end of the last line, separated by a space and followed
 * by one, so it reads as part of the sentence being written; the text node
 * transforms then turn a `#file(…)` token into its pill.
 */
function ExternalInsertPlugin({ composerId }: { composerId?: string }) {
  const [editor] = useLexicalComposerContext()
  useEffect(() => {
    return onComposerInsert(({ text, inline, submit, focus }) => {
      // One that sends itself is the composer's (`Composer`).
      if (submit) return
      editor.update(() => {
        const root = $getRoot()
        // A file is a draft too, though it has no text of its own.
        const drafting =
          root.getTextContent().trim().length > 0 ||
          $attachmentIdsInDraft().size > 0
        if (inline) {
          // A list or a code block is not a sentence to join: the reference
          // starts a paragraph of its own after it.
          const lastChild = root.getLastChild()
          const last = $isParagraphNode(lastChild)
            ? lastChild
            : $createParagraphNode()
          if (last !== lastChild) root.append(last)
          const tail = last.getTextContent()
          if (tail.length > 0 && !/\s$/.test(tail)) {
            last.append($createTextNode(' '))
          }
          last.append($createTextNode(text))
          const trailing = $createTextNode(' ')
          last.append(trailing)
          trailing.selectEnd()
          $opensNoMenu(text)
          return
        }
        if (!drafting) root.clear()
        const paragraph = $createParagraphNode()
        paragraph.append($createTextNode(text))
        root.append(paragraph)
        if (focus !== false) paragraph.selectEnd()
        $opensNoMenu(text, focus === false)
      })
      if (focus !== false) editor.focus()
    }, composerId)
  }, [editor, composerId])
  return null
}

/**
 * Take the caret when a surface asks for it, e.g. a "new chat" that reused
 * the untouched one already open, where nothing remounts to focus itself.
 */
function FocusOnRequestPlugin({
  enabled,
  composerId,
}: {
  enabled: boolean
  composerId?: string
}) {
  const [editor] = useLexicalComposerContext()
  useEffect(() => {
    if (!enabled) return
    return onComposerFocusRequest(() => editor.focus(), composerId)
  }, [editor, enabled, composerId])
  return null
}

/**
 * Toggle the editor's editable state when `disabled` flips.
 */
function EditablePlugin({ disabled }: { disabled?: boolean }) {
  const [editor] = useLexicalComposerContext()
  useEffect(() => {
    editor.setEditable(!disabled)
  }, [editor, disabled])
  return null
}

/**
 * Transition Lexical's editor between measured pixel heights without routing
 * keystrokes through React state. Measuring briefly restores intrinsic height;
 * the visible transition stays on the same contenteditable node, preserving
 * selection, IME composition and its capped internal scroll.
 */
function useAnimatedComposerHeight() {
  const frameRef = useRef<HTMLDivElement>(null)
  const editorRef = useRef<HTMLDivElement>(null)

  useLayoutEffect(() => {
    const frame = frameRef.current
    const editor = editorRef.current
    if (
      !frame ||
      !editor ||
      typeof MutationObserver === 'undefined' ||
      typeof ResizeObserver === 'undefined'
    ) {
      return
    }

    let previousFrameSize: ComposerEditorSize | null = null
    let resizeFrame: number | null = null
    let instantResetFrame: number | null = null
    let pendingResize: 'content' | 'container' | null = null

    const clearInstantMode = () => {
      editor.removeAttribute('data-composer-height-mode')
      instantResetFrame = null
    }

    const resetInstantModeAfterFrame = () => {
      if (instantResetFrame !== null) {
        window.cancelAnimationFrame(instantResetFrame)
      }
      instantResetFrame = window.requestAnimationFrame(clearInstantMode)
    }

    const retargetHeight = (animate: boolean) => {
      const currentHeight = editor.getBoundingClientRect().height
      if (currentHeight <= 0) return
      const scrollTop = editor.scrollTop

      editor.dataset.composerHeightMode = 'instant'
      editor.dataset.composerHeightMeasuring = ''
      const targetHeight = editor.getBoundingClientRect().height
      if (targetHeight <= 0) {
        editor.removeAttribute('data-composer-height-measuring')
        clearInstantMode()
        return
      }

      if (!editor.hasAttribute('data-composer-height-ready')) {
        editor.style.setProperty(
          '--composer-editor-height',
          `${targetHeight}px`,
        )
        editor.dataset.composerHeightReady = ''
        editor.removeAttribute('data-composer-height-measuring')
        editor.scrollTop = scrollTop
        resetInstantModeAfterFrame()
        return
      }

      editor.style.setProperty('--composer-editor-height', `${currentHeight}px`)
      editor.removeAttribute('data-composer-height-measuring')
      // Commit the current visual height as the transition's new baseline.
      void editor.offsetHeight
      editor.scrollTop = scrollTop

      if (animate && Math.abs(targetHeight - currentHeight) > 0.5) {
        if (instantResetFrame !== null) {
          window.cancelAnimationFrame(instantResetFrame)
          instantResetFrame = null
        }
        clearInstantMode()
        editor.style.setProperty(
          '--composer-editor-height',
          `${targetHeight}px`,
        )
        return
      }

      editor.style.setProperty('--composer-editor-height', `${targetHeight}px`)
      resetInstantModeAfterFrame()
    }

    const scheduleResize = (kind: 'content' | 'container') => {
      // Direct/container manipulation wins when both happen in one frame.
      if (pendingResize !== 'container') pendingResize = kind
      if (resizeFrame !== null) return
      resizeFrame = window.requestAnimationFrame(() => {
        const nextResize = pendingResize
        pendingResize = null
        resizeFrame = null
        retargetHeight(nextResize === 'content')
      })
    }

    const initialRect = editor.getBoundingClientRect()
    if (initialRect.width > 0 && initialRect.height > 0) {
      editor.dataset.composerHeightMode = 'instant'
      editor.style.setProperty(
        '--composer-editor-height',
        `${initialRect.height}px`,
      )
      editor.dataset.composerHeightReady = ''
      resetInstantModeAfterFrame()
    }

    const mutationObserver = new MutationObserver(() => {
      scheduleResize('content')
    })
    mutationObserver.observe(editor, {
      characterData: true,
      childList: true,
      subtree: true,
    })

    const frameObserver = new ResizeObserver(() => {
      const rect = frame.getBoundingClientRect()
      if (rect.width <= 0 || rect.height <= 0) return
      const nextSize = { width: rect.width, height: rect.height }
      const resizeKind = classifyComposerResize(previousFrameSize, nextSize)
      previousFrameSize = nextSize
      if (
        resizeKind === 'container' ||
        (resizeKind === 'initial' &&
          !editor.hasAttribute('data-composer-height-ready'))
      ) {
        scheduleResize('container')
      }
    })
    frameObserver.observe(frame)

    return () => {
      mutationObserver.disconnect()
      frameObserver.disconnect()
      if (resizeFrame !== null) window.cancelAnimationFrame(resizeFrame)
      if (instantResetFrame !== null) {
        window.cancelAnimationFrame(instantResetFrame)
      }
      editor.removeAttribute('data-composer-height-measuring')
      editor.removeAttribute('data-composer-height-mode')
      editor.removeAttribute('data-composer-height-ready')
      editor.style.removeProperty('--composer-editor-height')
    }
  }, [])

  return { editorRef, frameRef }
}

export interface LexicalShellHandle {
  clear: () => void
}

interface LexicalShellExtendedProps extends LexicalShellProps {
  /** Optional one-shot initializer that runs once on mount inside the editor. */
  initialContent?: (editor: LexicalEditor) => void
  functionEntries?: FunctionEntry[]
  /**
   * File search under the conversation's working directory. Enables files
   * in the `@` menu and the `#` file-only menu; absent = functions only.
   */
  searchFiles?: FileSearchFn
  /** Where a clicked file pill opens; absent = clicking only selects it. */
  onOpenFileMention?: (ref: FileMentionRef) => void
  /** The composer card the typeahead menus align to (width and left edge). */
  menuFrameRef?: RefObject<HTMLElement | null>
  /** Up/Down browse a message history: return text to load ('' clears), or null. */
  onHistoryNav?: (direction: 'up' | 'down') => string | null
  /** Where worker mention searches are asked from (session, folder). */
  mentionContext?: MentionSearchContext
}

export function LexicalShell({
  lexicalEditorRef,
  onChange,
  onSubmit,
  placeholder = 'Send a message…',
  ariaLabel = 'message composer',
  disabled,
  autoFocus,
  externalInput = true,
  composerId,
  initialContent,
  functionEntries,
  searchFiles,
  onOpenFileMention,
  menuFrameRef,
  onHistoryNav,
  mentionContext,
  slashCompact = true,
  slashHarness,
}: LexicalShellExtendedProps) {
  /* LexicalComposer reads initialConfig once on mount; lock it behind useMemo
 so the initializer callback identity doesn't trigger a remount on re-render. */
  // biome-ignore lint/correctness/useExhaustiveDependencies: initialContent is a one-shot mount initializer; capturing later changes would force a remount and lose editor state.
  const initialConfig = useMemo(
    () => ({
      ...baseConfig,
      editorState: initialContent ?? null,
    }),
    [],
  )
  /* Shared between the mentions plugin (the producer) and SubmitOnEnter
     (the consumer) so we can suppress submit when the typeahead is up. */
  const menuOpenRef = useRef(false)
  const { editorRef, frameRef } = useAnimatedComposerHeight()
  const mentionActions = useMemo(
    () => ({ openFile: onOpenFileMention }),
    [onOpenFileMention],
  )
  return (
    <LexicalComposer initialConfig={initialConfig}>
      {/* The pills render through a portal from inside the editor, so the
 provider has to sit inside the composer for them to see it. */}
      <ComposerMentionContext.Provider value={mentionActions}>
        <div ref={frameRef} className="relative">
          <RichTextPlugin
            contentEditable={
              <ContentEditable
                ref={editorRef}
                aria-label={ariaLabel}
                aria-placeholder={placeholder}
                // The workspace's chords pass through the caret (a tab or
                // pane switch from the composer, as from the page search).
                data-keybindings-allow={WORKSPACE_KEYS_WHILE_SEARCHING}
                placeholder={
                  <div className="composer-placeholder px-3 py-2">
                    {placeholder}
                  </div>
                }
                className="composer-editor px-3 py-2"
              />
            }
            ErrorBoundary={LexicalErrorBoundary}
          />
        </div>
        <HistoryPlugin />
        {lexicalEditorRef ? (
          <EditorRefPlugin editorRef={lexicalEditorRef} />
        ) : null}
        <ClearEditorPlugin />
        <ChangePlugin isFilled={Boolean(initialContent)} onChange={onChange} />
        {/* The WYSIWYG blocks: `- ` / `1. ` start a list, "``` " a code
 block, `` `x` `` inline code (see lexical/composer-markdown). */}
        <ListPlugin />
        <MarkdownShortcutPlugin transformers={COMPOSER_SHORTCUT_TRANSFORMERS} />
        <ComposerTabPlugin />
        <ComposerListExitPlugin />
        <ComposerPastePlugin />
        <ComposerLinesPlugin />
        <ComposerEnterPlugin onSubmit={onSubmit} menuOpenRef={menuOpenRef} />
        <PillArrowNavPlugin />
        <HistoryNavPlugin onNav={onHistoryNav} menuOpenRef={menuOpenRef} />
        {/* After HistoryNavPlugin on purpose: same priority, later registration. */}
        <ArrowOutOfCodePlugin menuOpenRef={menuOpenRef} />
        {externalInput ? (
          <ExternalInsertPlugin composerId={composerId} />
        ) : null}
        {/* Opening a session is a request to write in it, so the first
 keystroke should land in the message rather than be spent aiming.
 Lexical's own plugin waits for the editable node, which a bare
 focus() call on mount does not. */}
        {autoFocus === true && disabled !== true ? <AutoFocusPlugin /> : null}
        <FocusOnRequestPlugin
          enabled={disabled !== true && externalInput}
          composerId={composerId}
        />
        <EditablePlugin disabled={disabled} />
        <MentionsPlugin
          menuOpenRef={menuOpenRef}
          functionEntries={functionEntries}
          searchFiles={searchFiles}
          frameRef={menuFrameRef}
          mentionContext={mentionContext}
        />
        {searchFiles ? (
          <FileMentionsPlugin
            menuOpenRef={menuOpenRef}
            searchFiles={searchFiles}
            frameRef={menuFrameRef}
          />
        ) : null}
        <SlashCommandsPlugin
          menuOpenRef={menuOpenRef}
          frameRef={menuFrameRef}
          compact={slashCompact}
          harness={slashHarness}
        />
        <FunctionMentionTransformPlugin />
        <FileMentionTransformPlugin />
        <SlashCommandTransformPlugin />
        <WorkerMentionTransformPlugin />
      </ComposerMentionContext.Provider>
    </LexicalComposer>
  )
}
