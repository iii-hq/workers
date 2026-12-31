import type { Editor } from '@tiptap/core'
import { isHistoryTransaction } from '@tiptap/pm/history'
import type { EditorState, Transaction } from '@tiptap/pm/state'
import { useCallback, useEffect, useRef, useState } from 'react'
import { type AtMatch, useAtTrigger } from '@/lib/mentions/at-trigger'
import { caretShift, isDraftLoad, isWrittenElsewhere } from './draft'
import { isPasted } from './paste'
import { atCaret, type ComposerTrigger, findTrigger } from './trigger'

/**
 * The half-typed sign at the caret, followed through every edit and caret
 * move; null while no menu belongs there.
 */
export function useComposerTrigger(
  editor: Editor | null,
  {
    ownCommands,
    hasFiles,
    hasPulls,
  }: { ownCommands: boolean; hasFiles: boolean; hasPulls: boolean },
): {
  trigger: ComposerTrigger | null
  /** The `@` search, which can go on past a space. */
  at: ReturnType<typeof useAtTrigger>
  /** Closes the menu until another sign is typed. */
  dismiss: () => void
  /** The sign out of the editor, which can be ahead of what is drawn. */
  now: () => ComposerTrigger | null
} {
  const at = useAtTrigger()
  const { follow: followAt, drop: dropAt } = at
  const [caught, setTrigger] = useState<ComposerTrigger | null>(null)
  // A name with spaces can end by what the search found, without a key.
  const trigger = caught?.kind === 'mention' && !at.trigger ? null : caught
  /** Where the signs stand whose menu was closed: for as long as they do. */
  const dismissed = useRef<number[]>([])
  /** The latest drafts with such a sign: an undo or redo can bring it back. */
  const closedIn = useRef<Array<{ doc: EditorState['doc']; signs: number[] }>>(
    [],
  )
  const remember = useCallback((doc: EditorState['doc']) => {
    // The same words typed anew are a question of their own.
    const others = closedIn.current.filter((known) => !known.doc.eq(doc))
    const signs = [...new Set(dismissed.current)]
    closedIn.current =
      signs.length > 0 ? [...others.slice(-99), { doc, signs }] : others
  }, [])
  /** Where the signs stand that were followed before this edit. */
  const followed = useRef<Array<number | null>>([])
  // A draft that was put in whole asks for nothing until it is edited.
  const untouched = useRef<EditorState['doc'] | null>(null)
  // Also the one the editor opened with, such as an unsent message.
  useEffect(() => {
    untouched.current = editor?.state.doc ?? null
    dismissed.current = []
    closedIn.current = []
  }, [editor])
  useEffect(() => {
    if (!editor) return
    // The `@` search in which an input method's open word began.
    let began: { start: number; at: number; text: string } | null = null
    let composed = false
    const follow = ({
      transaction,
      appendedTransactions = [],
    }: {
      transaction?: Transaction
      appendedTransactions?: Transaction[]
    } = {}) => {
      if (editor.isDestroyed) return
      const { doc } = editor.state
      const all = transaction ? [transaction, ...appendedTransactions] : []
      if (transaction && isDraftLoad(transaction)) {
        untouched.current = doc
        dismissed.current = []
        closedIn.current = []
      }
      for (const tr of all) {
        const shift = caretShift(tr)
        // The first place in the caret's line: what is above has not moved.
        const line =
          shift === undefined
            ? 0
            : tr.before.resolve(tr.selection.from - shift).start()
        dismissed.current = dismissed.current.flatMap((from) => {
          if (shift !== undefined) return from < line ? from : from + shift
          const { pos, deletedAfter } = tr.mapping.mapResult(from)
          return deletedAfter ? [] : pos
        })
      }
      if (all.some(isHistoryTransaction)) {
        const known = closedIn.current.find((draft) => draft.doc.eq(doc))
        if (known) dismissed.current.push(...known.signs)
      }
      const changed = all.some((tr) => tr.docChanged)
      if (isWrittenElsewhere(editor)) {
        if (changed) remember(doc)
        return
      }
      const asks = doc !== untouched.current
      let next = asks
        ? findTrigger(editor.state, { ownCommands, hasFiles, hasPulls })
        : null
      /** Where the `@` search began, also while another sign is on show. */
      let searched: number | null = null
      const caret = asks ? atCaret(editor.state) : null
      if (caret) {
        // `@` alone goes on past a space, while a name fits, and behind
        // another sign: a name can have one.
        const { start, ...place } = caret
        const search = (at: number): AtMatch => {
          const query = place.text.slice(at + 1, place.caret)
          return {
            leadOffset: at,
            matchingString: query,
            replaceableString: `@${query}`,
          }
        }
        const direct = next?.kind === 'mention' ? next : null
        let match = followAt(direct && search(direct.from - start), place)
        // Its open text can have spaces of its own (`hui yi`), which end a
        // search that the finished word goes on with.
        const { composing } = editor.view
        if (!match && composed && !composing) {
          const same =
            began?.start === start && place.text.startsWith(began.text)
          if (began && same) match = followAt(search(began.at), place)
        }
        if (!composing) {
          const text = place.text.slice(0, place.caret)
          began = match && { start, at: match.leadOffset, text }
        }
        composed = composing
        searched = match && start + match.leadOffset
        if (!next || direct) {
          next = match && {
            kind: 'mention',
            query: match.matchingString,
            from: start + match.leadOffset,
            to: start + place.caret,
            leads: false,
          }
        }
      } else {
        dropAt()
      }
      // Nobody typed the sign a pasted text ends in: it starts closed. Pasted
      // into an open menu, the text is searched for.
      if (all.some(isPasted)) {
        for (const from of [next?.from, searched]) {
          if (from != null && !followed.current.includes(from)) {
            dismissed.current.push(from)
          }
        }
      }
      // Without the caret the menu is only hidden: it comes back with it.
      const closed = !next || dismissed.current.includes(next.from)
      const shown = editor.isFocused && !closed ? next : null
      followed.current = [shown?.from ?? null, searched]
      if (changed) remember(doc)
      setTrigger((current) =>
        current?.kind === shown?.kind &&
        current?.query === shown?.query &&
        current?.from === shown?.from &&
        current?.leads === shown?.leads
          ? current
          : shown,
      )
    }
    // ProseMirror's own listener comes first and has queued its last read of
    // the page by then; it says nothing when the word was there before.
    const afterWord = () => queueMicrotask(() => follow())
    const { dom } = editor.view
    dom.addEventListener('compositionend', afterWord)
    editor.on('transaction', follow)
    editor.on('blur', follow)
    return () => {
      dom.removeEventListener('compositionend', afterWord)
      editor.off('transaction', follow)
      editor.off('blur', follow)
    }
  }, [editor, ownCommands, hasFiles, hasPulls, followAt, dropAt, remember])

  return {
    trigger,
    at,
    dismiss: () => {
      if (trigger) {
        dismissed.current.push(trigger.from)
        if (editor) remember(editor.state.doc)
      }
      setTrigger(null)
    },
    now: () => {
      if (!editor || editor.isDestroyed) return null
      if (editor.state.doc === untouched.current) return null
      const found = findTrigger(editor.state, {
        ownCommands,
        hasFiles,
        hasPulls,
      })
      return found && dismissed.current.includes(found.from) ? null : found
    },
  }
}
