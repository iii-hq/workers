// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { type RefObject, useEffect, useRef } from 'react'
import type { NextPrompt } from '@/hooks/use-next-prompt'

/**
 * Tab or → takes the suggestion into the empty box, as text the person can
 * change; Escape is rid of it. Heard before the editor, and only while the
 * suggestion is on screen: that is an empty box, where no menu can be open.
 */
export function useNextPromptKeys(
  shellRef: RefObject<HTMLElement | null>,
  suggestion: NextPrompt | undefined,
  accept: (text: string) => void,
): void {
  const acceptRef = useRef(accept)
  acceptRef.current = accept
  useEffect(() => {
    const shell = shellRef.current
    if (!shell || !suggestion) return
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return
      if (event.shiftKey || event.altKey || event.metaKey || event.ctrlKey)
        return
      const takes = event.key === 'Tab' || event.key === 'ArrowRight'
      if (!takes && event.key !== 'Escape') return
      const inEditor =
        event.target instanceof Element &&
        event.target.closest('[contenteditable="true"]') !== null
      if (!inEditor || !shell.querySelector('[data-next-prompt]')) return
      event.preventDefault()
      event.stopPropagation()
      if (takes) acceptRef.current(suggestion.text)
      else suggestion.dismiss()
    }
    shell.addEventListener('keydown', onKeyDown, true)
    return () => shell.removeEventListener('keydown', onKeyDown, true)
  }, [shellRef, suggestion])
}
