// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/THIRD_PARTY_NOTICES.md.
// Changed for ADE.

import { Extension } from '@tiptap/core'
import { AllSelection, Plugin, TextSelection } from '@tiptap/pm/state'
import type { EditorView } from '@tiptap/pm/view'
import { shortcutPlatform } from '@/lib/keybindings/bindings'

function isComposingSelectAll(view: EditorView, event: KeyboardEvent) {
  if (
    !view.editable ||
    !view.composing ||
    event.defaultPrevented ||
    event.repeat
  )
    return false
  if (!event.metaKey || event.ctrlKey || event.altKey || event.shiftKey)
    return false
  const key = event.key.toLowerCase()
  if (key === 'a') return true
  if (event.code !== 'KeyA') return false
  return (
    event.key === 'Process' || (event.key.length === 1 && !/^[a-z]$/.test(key))
  )
}

// macOS can consume Cmd+A to commit marked text while ProseMirror skips its keymap.
export const ComposerImeSelectAll = Extension.create({
  name: 'composer-ime-select-all',
  addProseMirrorPlugins() {
    if (shortcutPlatform() !== 'mac') return []
    let preserveAllSelection = false
    return [
      new Plugin({
        appendTransaction(transactions, { selection: before }, state) {
          if (!preserveAllSelection) return null
          if (
            !(before instanceof AllSelection) ||
            transactions.some((tr) => tr.docChanged || tr.getMeta('pointer'))
          ) {
            preserveAllSelection = false
            return null
          }
          const { selection: next } = state
          if (!(next instanceof TextSelection)) return null
          preserveAllSelection = false
          // Delayed IME cleanup reads back only text, omitting leading rules included by atStart.
          const range = TextSelection.between(before.$from, before.$to)
          if (next.empty || next.from !== range.from || next.to !== range.to)
            return null
          return state.tr.setSelection(new AllSelection(state.doc))
        },
        view(view) {
          const controller = new AbortController()
          const { signal } = controller
          let generation = 0
          let pending = false
          const cancel = ({ type }: Event) => {
            generation++
            pending = false
            if (type !== 'keyup') preserveAllSelection = false
          }
          const onKeyDown = (event: KeyboardEvent) => {
            cancel(event)
            pending = isComposingSelectAll(view, event)
          }
          const onCompositionEnd = () => {
            if (!pending) return
            pending = false
            const current = generation
            // ProseMirror queues the final DOM flush in its own compositionend listener.
            queueMicrotask(() => {
              if (current !== generation || signal.aborted || view.isDestroyed)
                return
              if (!view.editable || view.composing || !view.hasFocus()) return
              view.dispatch(
                view.state.tr.setSelection(new AllSelection(view.state.doc)),
              )
              preserveAllSelection =
                view.state.selection instanceof AllSelection
            })
          }
          for (const type of [
            'keyup',
            'blur',
            'pointerdown',
            'mousedown',
            'compositionstart',
          ]) {
            view.dom.addEventListener(type, cancel, { signal })
          }
          view.dom.addEventListener('keydown', onKeyDown, { signal })
          view.dom.addEventListener('compositionend', onCompositionEnd, {
            signal,
          })
          return { destroy: () => controller.abort() }
        },
      }),
    ]
  },
})
