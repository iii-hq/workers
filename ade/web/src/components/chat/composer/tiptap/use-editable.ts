// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import type { Editor } from '@tiptap/core'
import { useEffect, useRef } from 'react'

/** Locks and unlocks the editor. A caret that was in it comes back. */
export function useEditable(editor: Editor | null, disabled: boolean): void {
  const resume = useRef(false)
  useEffect(() => {
    // One that TipTap took away; the next one comes with this state.
    if (!editor || editor.isDestroyed) return
    const { dom } = editor.view
    const page = dom.ownerDocument
    if (disabled && editor.isEditable) resume.current = editor.view.hasFocus()
    editor.setEditable(!disabled, false)
    if (!resume.current) return
    if (disabled) {
      // Unless the person went somewhere else meanwhile.
      const leave = (event: FocusEvent) => {
        if (!event.composedPath().includes(dom)) resume.current = false
      }
      page.addEventListener('focusin', leave, true)
      return () => page.removeEventListener('focusin', leave, true)
    }
    resume.current = false
    if (page.activeElement === page.body || page.activeElement === dom) {
      editor.view.focus()
    }
  }, [editor, disabled])
}
