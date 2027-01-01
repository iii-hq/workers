// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import type { EditorView } from '@tiptap/pm/view'

/**
 * Waits for the end of an input method's open word: something put into the
 * draft before that doubles the word. Each entry of `waits` ends one early.
 */
export function compositionEnd(
  view: EditorView,
  signal: AbortSignal,
  waits: Set<() => void>,
): Promise<void> | undefined {
  if (!view.composing || signal.aborted) return undefined
  const { dom } = view
  return new Promise((resolve) => {
    const finish = () => {
      dom.removeEventListener('compositionend', finish)
      signal.removeEventListener('abort', finish)
      waits.delete(finish)
      resolve()
    }
    waits.add(finish)
    // ProseMirror's own listener comes first and has queued its last read of
    // the page by then.
    dom.addEventListener('compositionend', finish)
    signal.addEventListener('abort', finish)
  })
}
