// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import type { Editor } from '@tiptap/core'
import { type EditorState, Selection } from '@tiptap/pm/state'
import { EditorContent, useEditor } from '@tiptap/react'
import {
  type Ref,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { draftText, type OpenedDraft } from '@/lib/composer-editor/opened-draft'
import { tokenReplacements } from '@/lib/composer-editor/token-replacements'
import { markAsClipboardEdit } from '@/lib/composer-editor/undo-grouping'
import type { EditorPlace, SavedPlace } from '@/lib/composer-place'
import { WORKSPACE_KEYS_WHILE_SEARCHING } from '@/lib/workspace-keys'
import { pastesIntoCode } from './code-position'
import { compositionEnd } from './composition-end'
import {
  attachmentIds,
  type ChipPlacement,
  caretToEnd,
  copiedDraft,
  type DraftChip,
  insertChips,
  isBlank,
  keepingSelection,
  leaveChip,
  loadDraft,
  openWithChips,
  removeChips,
  type SentDraft,
  sentDraft,
} from './draft'
import { COMPOSER_EXTENSIONS, COMPOSER_SCHEMA } from './extensions'
import { holdEditorPlace } from './hold-place'
import { type ComposerKeyHandlers, handleComposerKey } from './keys'
import { type ComposerChips, ComposerChipsContext } from './nodes'
import {
  dropText,
  insertDraftText,
  insertPastedText,
  pastedText,
} from './paste'
import {
  choicesChanged,
  openAsOwn,
  recallDraft,
  rememberDraft,
  skillsOfDraft,
  takeBackAtCaret,
} from './skill-phrases'
import { useEditable } from './use-editable'
import { wrapSelection } from './wrap-selection'
import './draft-editor.css'

export interface DraftEditorHandle {
  focus: () => void
  /** The draft as a message, with each chip's place. */
  read: () => SentDraft
  /** The skills whose phrases are lit and go along with the message. */
  skills: () => string[]
  /** The person took one of them back, or picked one, since the draft opened. */
  choseSkills: () => boolean
  /** Open another draft; it starts its own undo history. `sentWith`: it is a
   *  message of the person's that waits, and these skills go with it. */
  load: (
    text: string,
    chips?: readonly DraftChip[],
    sentWith?: readonly string[],
  ) => void
  /** Text as if it were pasted, with files' chips at their places in it. */
  insertText: (text: string, chips?: DraftChip[]) => void
  /**
   * Text from another surface, at the end: in the last line, or on its own.
   * All of it in one call: a code block's lines mean nothing one by one.
   * On its own it can leave the caret where the person has it.
   */
  append: (text: string, inline: boolean, keepCaret?: boolean) => void
  /**
   * Put a mention's token where the caret is, with a space behind it, and take
   * the focus. Selected words stay, it goes behind them. Code holds only text:
   * from there it goes to the end of the draft.
   */
  mention: (token: string) => void
  insertChips: (
    ids: readonly string[],
    placement: ChipPlacement,
    spaced?: boolean,
  ) => void
  removeChips: (ids: ReadonlySet<string>) => void
  /**
   * Resolves when the word an input method is writing is done, another draft
   * is opened or `signal` ends it; undefined when no word is open. For what
   * comes into the draft by itself, such as a pasted picture once it is read.
   */
  waitForComposition: (signal: AbortSignal) => Promise<void> | undefined
  /** Mark the caret or selection, or a place in the saved text, for later. */
  holdPlace: (at?: SavedPlace | null) => EditorPlace | null
  /** The draft as it is saved. */
  text: () => string | null
  editor: () => Editor | null
}

interface DraftEditorProps {
  ref: Ref<DraftEditorHandle>
  /** The chat the draft belongs to. Without one nothing of it is remembered. */
  chatId?: string
  initialText: string
  initialChips: readonly DraftChip[]
  placeholder: string
  ariaLabel: string
  disabled: boolean
  autoFocus: boolean
  chips: ComposerChips
  keys: ComposerKeyHandlers
  /** The editor on the page; another one after a slow start. */
  onEditor?: (editor: Editor | null) => void
  /** The person changed the draft: its text, and the chips now in it. */
  onChange: (text: string, chips: string[]) => void
  /** True = the paste was taken (files, a copied prompt). */
  onPaste: (event: ClipboardEvent) => boolean
  /** `chips`: the files in the copied part, placed in its text. */
  onCopy: (event: ClipboardEvent, chips: SentDraft['chips']) => void
}

const NO_MODIFIERS = {
  shiftKey: false,
  altKey: false,
  metaKey: false,
  ctrlKey: false,
}

const sameIds = (a: readonly string[], b: readonly string[]) =>
  a.length === b.length && a.every((id, index) => id === b[index])

/**
 * TipTap takes an editor away that isn't on the page a millisecond after it was
 * made, and makes another. On a slow start the first commit still holds the
 * old one, whose `view` throws.
 */
function onPage(editor: Editor | null): Editor | null {
  return editor && !editor.isDestroyed ? editor : null
}

/** A long draft opens where the caret is, at its end. */
function showEnd(editor: Editor): void {
  const { dom } = editor.view
  dom.scrollTop = dom.scrollHeight
}

/**
 * What a dictation tool of the system inserts goes in as pasted text does.
 * Chromium leaves the caret a letter early for each line break in it, and in
 * the place of a selected chip. No key comes with it that would say so before.
 */
function insertAtOnce(editor: Editor, event: InputEvent): boolean {
  const { inputType, data } = event
  if (inputType !== 'insertText' || !data) return false
  // ProseMirror reads a line break alone as Enter.
  const isLines = /[\r\n]/.test(data) && /\S/.test(data)
  const { view } = editor
  const wasChip = leaveChip(view)
  if (!wasChip && !isLines) return false
  // It can be meant for other words than the ones the caret is at.
  const [range] = event.getTargetRanges?.() ?? []
  if (range && !wasChip && view.state.selection.empty) {
    const { startContainer, startOffset, endContainer, endOffset } = range
    if (view.dom.contains(startContainer) && view.dom.contains(endContainer)) {
      const from = view.posAtDOM(startContainer, startOffset)
      const to = view.posAtDOM(endContainer, endOffset)
      // At the caret itself it would forget the style typing goes on in.
      if (from !== view.state.selection.from || to !== from)
        editor.commands.setTextSelection({ from, to })
    }
  }
  insertDraftText(editor, data.replace(/\r\n?/g, '\n'))
  return true
}

/**
 * The composer's editor. It owns the text: React hears of a change but never
 * sends the text back, so typing re-renders nothing but what listens.
 */
export function DraftEditor(props: DraftEditorProps) {
  const { ref, placeholder, ariaLabel, disabled, autoFocus, chips } = props
  // The editor is built once; its handlers read the current props here.
  const latest = useRef(props)
  useLayoutEffect(() => {
    latest.current = props
  })
  // In the editor from its first render: loaded later, chips would be drawn
  // while React is still mounting this.
  const [initial] = useState(() =>
    openWithChips(COMPOSER_SCHEMA, props.initialText, props.initialChips),
  )
  const opened = useRef<OpenedDraft>(initial)
  const [empty, setEmpty] = useState(
    props.initialText === '' && props.initialChips.length === 0,
  )
  // What the host knows. A caret step into styled words changes the document
  // but not the draft.
  const known = useRef({
    text: props.initialText,
    ids: attachmentIds(initial.doc),
  })

  const attributes = useMemo(
    () => ({
      class: 'composer-editor composer-rich px-3 py-2',
      role: 'textbox',
      'aria-multiline': 'true',
      'aria-label': ariaLabel,
      'aria-placeholder': placeholder,
      ...(disabled ? { 'aria-readonly': 'true' } : {}),
      // The workspace's chords pass through the caret.
      'data-keybindings-allow': WORKSPACE_KEYS_WHILE_SEARCHING,
      // Workers know the chat's composer by the classic editor's mark: the
      // voice worker writes into it and offers "As I said it" beside it.
      'data-lexical-editor': 'true',
    }),
    [ariaLabel, placeholder, disabled],
  )

  const report = (editor: Editor) => {
    const { doc } = editor.state
    const ids = attachmentIds(doc)
    const text = draftText(doc, opened.current)
    if (text === known.current.text && sameIds(ids, known.current.ids)) return
    known.current = { text, ids }
    setEmpty(text === '' && ids.length === 0)
    latest.current.onChange(text, ids)
  }

  const editor = useEditor(
    {
      extensions: COMPOSER_EXTENSIONS,
      content: initial.doc.toJSON(),
      editable: !disabled,
      // Pasted text is read as a draft (`insertDraftText`), not by paste rules.
      enablePasteRules: false,
      shouldRerenderOnTransaction: false,
      editorProps: {
        attributes,
        handleKeyDown: (view, event) => {
          const instance = editorRef.current
          if (!instance) return false
          // On phones and iPads ProseMirror hands some keys on later, as an
          // event of its own without modifiers: the real key's are used.
          const page = view.dom.ownerDocument.defaultView ?? window
          if (!(event instanceof page.KeyboardEvent)) {
            const { key, ...held } = lastKey.current
            const replayed: KeyboardEvent = event
            Object.assign(replayed, key === replayed.key ? held : NO_MODIFIERS)
          }
          return handleComposerKey(instance, view, event, latest.current.keys)
        },
        handleTextInput: wrapSelection,
        handlePaste: (view, event) => {
          const instance = editorRef.current
          if (!instance || !event.clipboardData) return false
          // Before anything looks at what stands beside the caret.
          leaveChip(view)
          if (latest.current.onPaste(event)) return true
          const text = pastedText(event.clipboardData)
          if (!text) return false
          insertPastedText(instance, text)
          return true
        },
        handleDrop: (view, event, _slice, moved) => {
          const instance = editorRef.current
          return instance && !moved ? dropText(instance, view, event) : false
        },
        handleDOMEvents: {
          // Chromium has one undo for the whole page: past the edits of
          // another field it would go on in here.
          beforeinput: (view, event) => {
            if (event.inputType.startsWith('history')) {
              if (view.hasFocus()) return false
              event.preventDefault()
              return true
            }
            const instance = editorRef.current
            if (!instance || view.composing || !insertAtOnce(instance, event))
              return false
            event.preventDefault()
            return true
          },
          // ProseMirror ends its own composition on a key press already.
          compositionstart: () => {
            composing.current = true
            return false
          },
          compositionend: () => {
            composing.current = false
            return false
          },
          keydown: (view, event) => {
            const { key, shiftKey, altKey, metaKey, ctrlKey } = event
            lastKey.current = { key, shiftKey, altKey, metaKey, ctrlKey }
            if (key !== 'Escape') return false
            // ProseMirror claims every Escape. True keeps it from doing so,
            // and one no menu wants goes on to the chat, which stops the turn.
            // The 229 is an IME's key too, for Safari, which ends first.
            const ime =
              composing.current || event.isComposing || event.keyCode === 229
            if (ime) event.stopPropagation()
            else if (latest.current.keys.menu(event) || takeBackAtCaret(view))
              event.preventDefault()
            return true
          },
          copy: (view, event) => copy(view.state, event),
          cut: (view, event) => {
            if (!view.editable || !copy(view.state, event)) return false
            view.dispatch(
              markAsClipboardEdit(view.state.tr.deleteSelection(), 'cut'),
            )
            return true
          },
        },
      },
      onUpdate: ({ editor: updated, transaction }) => {
        // A token finished by typing, or handed over as text, becomes its chip.
        const found = updated.view.composing
          ? []
          : tokenReplacements(updated.state.doc)
        if (found.length > 0) {
          // One step with what finished it, so undo never leaves it behind.
          const { tr } = updated.state
          tr.setMeta('appendedTransaction', transaction)
          for (const { from, to, node } of found) tr.replaceWith(from, to, node)
          updated.view.dispatch(tr)
          return
        }
        report(updated)
      },
    },
    [],
  )
  const editorRef = useRef<Editor | null>(null)
  const lastKey = useRef({ key: '', ...NO_MODIFIERS })
  const composing = useRef(false)
  const compositionWaits = useRef(new Set<() => void>())

  // Text alone goes on the clipboard, as the Markdown the message is.
  const copy = (state: EditorState, event: ClipboardEvent): boolean => {
    const { from, to, empty: nothing } = state.selection
    if (nothing || !event.clipboardData) return false
    event.preventDefault()
    const { text, chips } = copiedDraft(state.doc, from, to)
    event.clipboardData.setData('text/plain', text)
    latest.current.onCopy(event, chips)
    return true
  }

  // Before paint, so the draft never shows an empty composer first.
  useLayoutEffect(() => {
    editorRef.current = onPage(editor)
    latest.current.onEditor?.(editorRef.current)
    if (!editor || !editorRef.current) return
    const { tr, doc } = editor.state
    editor.view.dispatch(tr.setSelection(Selection.atEnd(doc)))
    showEnd(editor)
    const { chatId } = latest.current
    recallDraft(chatId, editor.view)
    return () => {
      if (onPage(editor)) rememberDraft(chatId, editor.state)
    }
  }, [editor])

  useEffect(() => {
    if (!editor) return
    const waits = compositionWaits.current
    return () => {
      for (const finish of waits) finish()
    }
  }, [editor])

  useEditable(editor, disabled)
  // Also when it is asked for later: a chat that was not ready when it opened.
  useEffect(() => {
    if (autoFocus) onPage(editor)?.view.focus()
  }, [editor, autoFocus])

  useLayoutEffect(() => {
    onPage(editor)?.view.setProps({ attributes })
  }, [editor, attributes])

  useImperativeHandle(
    ref,
    () => ({
      focus: () => onPage(editor)?.view.focus(),
      read: () =>
        editor ? sentDraft(editor.state.doc) : { text: '', chips: [] },
      skills: () => (onPage(editor) ? skillsOfDraft(editor.view) : []),
      choseSkills: () =>
        onPage(editor) !== null && choicesChanged(editor.state),
      load: (text, placed = [], sentWith) => {
        if (!onPage(editor)) return
        for (const finish of compositionWaits.current) finish()
        const { chatId } = latest.current
        rememberDraft(chatId, editor.state)
        opened.current = openWithChips(editor.schema, text, placed)
        loadDraft(editor, opened.current)
        if (sentWith) openAsOwn(editor.view, sentWith)
        else recallDraft(chatId, editor.view)
        known.current = { text, ids: attachmentIds(opened.current.doc) }
        showEnd(editor)
        setEmpty(text === '' && placed.length === 0)
      },
      insertText: (text, chips) => {
        if (onPage(editor)) insertDraftText(editor, text, { chips })
      },
      append: (text, inline, keepCaret) => {
        if (!onPage(editor)) return
        const write = () => {
          const { doc } = editor.state
          const last = doc.lastChild
          const open = last?.type.name === 'paragraph' && !last.content.size
          // The line it needs is part of it: one undo takes both.
          if (!inline && text && !open && !isBlank(doc)) {
            insertDraftText(editor, text, { newLineAt: doc.content.size })
            return
          }
          caretToEnd(editor, !inline)
          const { $from } = editor.state.selection
          const before = $from.nodeBefore
          // Something but blanks stands there; a chip counts.
          const goesOn = $from.parent
            .textBetween(0, $from.parentOffset, null, '\ufffc')
            .trim()
          const joins = inline && before && !/\s$/.test(before.text ?? '')
          insertDraftText(
            editor,
            inline ? `${joins ? ' ' : ''}${text} ` : text,
            { sameLine: inline && goesOn !== '' && !text.includes('\n') },
          )
        }
        if (keepCaret && !inline && !isBlank(editor.state.doc)) {
          keepingSelection(editor, write)
        } else {
          write()
        }
      },
      mention: (token) => {
        if (!onPage(editor)) return
        const { view } = editor
        // First behind the selected words: whether that is code counts, not
        // where the selection began.
        editor.commands.setTextSelection(editor.state.selection.to)
        const { doc } = editor.state
        if (pastesIntoCode(editor.state)) {
          if (doc.lastChild?.type.name !== 'paragraph') {
            // The line it needs is part of it: one undo takes both.
            insertDraftText(editor, `${token} `, {
              newLineAt: doc.content.size,
            })
            view.focus()
            return
          }
          caretToEnd(editor, false)
        }
        const before = editor.state.selection.$from.nodeBefore
        const touches =
          before?.isInline &&
          before.type.name !== 'hardBreak' &&
          !/[\s(]$/.test(before.text ?? '')
        insertDraftText(editor, `${touches ? ' ' : ''}${token} `)
        view.focus()
      },
      insertChips: (ids, placement, spaced) => {
        if (onPage(editor)) insertChips(editor, ids, placement, spaced)
      },
      removeChips: (ids) => {
        if (onPage(editor)) removeChips(editor, ids)
      },
      waitForComposition: (signal) =>
        onPage(editor)
          ? compositionEnd(editor.view, signal, compositionWaits.current)
          : undefined,
      text: () => {
        const live = onPage(editor)
        return live && draftText(live.state.doc, opened.current)
      },
      holdPlace: (at) => {
        const live = onPage(editor)
        return live && holdEditorPlace(live, () => opened.current, at)
      },
      editor: () => onPage(editor),
    }),
    [editor],
  )

  return (
    <ComposerChipsContext value={chips}>
      <div className="relative">
        <EditorContent editor={editor} />
        {empty ? (
          <div aria-hidden className="composer-placeholder px-3 py-2">
            {placeholder}
          </div>
        ) : null}
      </div>
    </ComposerChipsContext>
  )
}
