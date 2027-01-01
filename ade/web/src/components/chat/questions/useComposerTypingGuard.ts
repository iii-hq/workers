/* From T3 Code (https://github.com/pingdotgg/t3code, commit c97991e97859), MIT,
   Copyright (c) 2026 T3 Tools Inc. See ade/NOTICE. */
/* Its rules are T3's (`composerTypingGuard.ts`). T3's hook lives in its
   composer and draws it again at every letter; this one's owner is the whole
   chat, so it hears the page's own events and draws only when a question
   arrives, is held or is let go. That also fits any editor. */
import {
  type RefObject,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { useStableCallback } from '@/hooks/use-stable-callback'
import { isSendEvent, loadSendKey } from '@/lib/send-key'
import {
  COMPOSER_TYPING_IDLE_MS,
  createComposerTypingGuardState,
  updateComposerTypingGuard,
} from './composerTypingGuard'
import { createPageClock } from './page-clock'
import { isAnswerBox, isFileInputOf, isInComposer } from './question-keys'

const EVENTS = [
  'focusin',
  'focusout',
  'keydown',
  'beforeinput',
  'paste',
  'compositionstart',
  'compositionend',
  // The file dialog: opened by a click on its input, closed with a choice or
  // without one. A press in the page also means that it is gone.
  'click',
  'change',
  'cancel',
  'pointerdown',
]

export interface ComposerTypingGuard {
  /** Questions that arrived, and those of them that wait for a pause. */
  seen: ReadonlySet<string>
  held: ReadonlySet<string>
  /** The question that would show now, if any. */
  onRequests: (requestIds: readonly string[]) => void
  /** What was typed is done with: nothing waits for it any more. */
  onSend: () => void
  /** How long the person still counts as typing, in ms. */
  typingFor: () => number
}

/** Holds back a question that arrives while the person types in this chat's
 *  composer or picks a file for it, until they pause, send or leave it. */
export function useComposerTypingGuard(
  chatRef: RefObject<HTMLElement | null>,
): ComposerTypingGuard {
  const [initial] = useState(createComposerTypingGuardState)
  const guard = useRef(initial)
  const [clock] = useState(createPageClock)
  useEffect(() => clock.stop, [clock])
  const composing = useRef(false)
  const choosingFile = useRef(false)
  const [{ seen, held }, setKnown] =
    useState<Pick<ComposerTypingGuard, 'seen' | 'held'>>(initial)
  const dispatch = useCallback(
    (event: Parameters<typeof updateComposerTypingGuard>[1]) => {
      const next = updateComposerTypingGuard(guard.current, event)
      guard.current = next
      // `seen` only grows.
      setKnown((known) =>
        known.held === next.held && known.seen.size === next.seen.size
          ? known
          : { seen: next.seen, held: next.held },
      )
    },
    [],
  )
  const typed = useCallback(() => {
    clock.run(COMPOSER_TYPING_IDLE_MS)
    dispatch({ type: 'type', now: clock.now() })
  }, [clock, dispatch])
  /** Choosing a character or a file is typing, however long it takes. */
  const stillBusy = useCallback(() => {
    if (!composing.current && !choosingFile.current) return
    dispatch({ type: 'focus' })
    typed()
  }, [dispatch, typed])

  const hear = useStableCallback((event: Event) => {
    if (event.type === 'pointerdown') {
      choosingFile.current = false
      return
    }
    if (isFileInputOf(event.target, chatRef.current)) {
      choosingFile.current = event.type === 'click'
      if (event.type !== 'focusout') typed()
      return
    }
    if (['click', 'change', 'cancel'].includes(event.type)) return
    if (!isAnswerBox(event.target, chatRef.current)) return
    if (event.type === 'focusin') return dispatch({ type: 'focus' })
    if (event.type === 'focusout') {
      composing.current = false
      if (choosingFile.current) return
      const { relatedTarget } = event as FocusEvent
      if (!isInComposer(relatedTarget, chatRef.current)) {
        return dispatch({ type: 'blur' })
      }
      // On the way to a button of the composer the focus is nowhere yet. A
      // question let through now would replace the box and that button, and
      // leave the focus on the page.
      setTimeout(() => {
        if (choosingFile.current) return
        if (isAnswerBox(document.activeElement, chatRef.current)) return
        dispatch({ type: 'blur' })
      })
      return
    }
    choosingFile.current = false
    // A box that took the caret as it was drawn did so before anybody here
    // listened. What is typed in it says that it has the focus.
    dispatch({ type: 'focus' })
    if (event.type === 'compositionstart') composing.current = true
    if (event.type === 'compositionend') composing.current = false
    if (event.type !== 'keydown') return typed()
    const key = event as KeyboardEvent
    // Sending isn't typing: a second try must not make the wait longer.
    if (key.isComposing || !isSendEvent(loadSendKey(), key)) return typed()
    // The same key picks from a menu: sent is what left the field.
    const field = event.target as HTMLElement
    setTimeout(() => {
      if (!field.isConnected || !field.textContent?.trim()) {
        dispatch({ type: 'send' })
      }
    })
  })
  useEffect(() => {
    for (const name of EVENTS) document.addEventListener(name, hear, true)
    return () => {
      for (const name of EVENTS) document.removeEventListener(name, hear, true)
    }
  }, [hear])

  const typingFor = useCallback(() => {
    stillBusy()
    return guard.current.lastTypedAt + COMPOSER_TYPING_IDLE_MS - clock.now()
  }, [clock, stillBusy])

  useEffect(() => {
    if (held.size === 0) return
    let timer: ReturnType<typeof setTimeout>
    const check = () => {
      const left = typingFor()
      if (left > 0) timer = setTimeout(check, left)
      else dispatch({ type: 'idle' })
    }
    check()
    return () => clearTimeout(timer)
  }, [held, typingFor, dispatch])

  const onRequests = useCallback(
    (requestIds: readonly string[]) => {
      stillBusy()
      dispatch({ type: 'requests', requestIds, now: clock.now() })
    },
    [clock, stillBusy, dispatch],
  )
  const onSend = useCallback(() => dispatch({ type: 'send' }), [dispatch])
  return useMemo(
    () => ({ seen, held, onRequests, onSend, typingFor }),
    [seen, held, onRequests, onSend, typingFor],
  )
}
