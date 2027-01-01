// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

import { type RefObject, useEffect, useRef } from 'react'
import type { NextPrompt } from '@/hooks/use-next-prompt'

/** What the hint's `pointer-coarse:` goes by. */
const TOUCH = '(pointer: coarse)'
/** A Japanese keyboard's space. */
const FULL_WIDTH_SPACE = '\u3000'

/**
 * Tab or → takes the suggestion into the empty box, as text the person can
 * change; Escape is rid of it. A touch keyboard has neither, so there a space
 * takes it: at the start of an empty box it has no other use. Heard before the
 * editor, and only while the suggestion is on screen: that is an empty box,
 * where no menu can be open.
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
    const offered = (target: EventTarget | null) =>
      target instanceof Element &&
      target.closest('[contenteditable="true"]') !== null &&
      shell.querySelector('[data-next-prompt]') !== null
    // A space of a keyboard that is plugged in, also on a touch screen.
    let ofAKeyboard = false
    const onKeyDown = (event: KeyboardEvent) => {
      ofAKeyboard = event.code === 'Space'
      if (event.isComposing || event.keyCode === 229) return
      if (event.shiftKey || event.altKey || event.metaKey || event.ctrlKey)
        return
      const takes = event.key === 'Tab' || event.key === 'ArrowRight'
      if (!takes && event.key !== 'Escape') return
      if (!offered(event.target)) return
      event.preventDefault()
      event.stopPropagation()
      if (takes) acceptRef.current(suggestion.text)
      else suggestion.dismiss()
    }
    // A touch keyboard's keydown doesn't say which key it was; the text does.
    const onBeforeInput = (event: InputEvent) => {
      if (event.data !== ' ' && event.data !== FULL_WIDTH_SPACE) return
      if (ofAKeyboard) return
      // In the middle of a word being composed it can't be stopped, nor meant.
      if (event.isComposing || !event.cancelable) return
      if (!window.matchMedia(TOUCH).matches || !offered(event.target)) return
      event.preventDefault()
      event.stopPropagation()
      acceptRef.current(suggestion.text)
    }
    shell.addEventListener('keydown', onKeyDown, true)
    shell.addEventListener('beforeinput', onBeforeInput, true)
    return () => {
      shell.removeEventListener('keydown', onKeyDown, true)
      shell.removeEventListener('beforeinput', onBeforeInput, true)
    }
  }, [shellRef, suggestion])
}
