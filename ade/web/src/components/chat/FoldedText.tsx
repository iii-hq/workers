/*
 * The fold of a long message is T3 Code's (https://github.com/pingdotgg/t3code,
 * commit a8c6b102f7541d272ce7facf9d161c5715225a38, `useTallEnoughToFold.ts` and
 * `CollapsibleUserMessageBody`). Copyright (c) 2026 T3 Tools Inc. MIT License,
 * see `ade/NOTICE`.
 *
 * Changed here: the first measurement is taken before the first frame, a search
 * opens the fold (the chat's own and the browser's), and opening it lets go of
 * the chat's end.
 */
import {
  createContext,
  type ReactNode,
  useContext,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { flushSync } from 'react-dom'
import { Button } from '@/components/ui/Button'

/** Stops the list from following its end. A list that follows would keep the
 *  end in view while the message grows, and what is to be read runs away. */
export const LetGoOfEndContext = createContext<() => void>(() => {})

const OPEN = 'chat-fold-open'
/** What a folded message shows, and the part of it that fades out, in rem:
 *  `.chat-user-fold` has the same. */
const FOLDED_REM = 11
const FADE_REM = 1.75

const remPx = () =>
  Number.parseFloat(getComputedStyle(document.documentElement).fontSize) || 16

/** Opens the fold that hides `range`. False when none does. */
export function openFoldOver(range: Range): boolean {
  const fold = range.startContainer.parentElement?.closest('[data-folded]')
  if (!fold) return false
  const clear = fold.getBoundingClientRect().bottom - FADE_REM * remPx()
  if (range.getBoundingClientRect().bottom <= clear) return false
  // At once, not with the next draw: the list scrolls by the open message.
  fold.removeAttribute('data-folded')
  fold.dispatchEvent(new Event(OPEN))
  return true
}

/**
 * A long text, folded to its first lines until the person opens it. Only when
 * there is at least as much hidden as shown, so opening it is worth a click.
 */
export function FoldedText({ children }: { children: ReactNode }) {
  const foldRef = useRef<HTMLDivElement>(null)
  const contentRef = useRef<HTMLDivElement>(null)
  const buttonRef = useRef<HTMLButtonElement>(null)
  const [long, setLong] = useState(false)
  const [open, setOpen] = useState(false)
  const letGoOfEnd = useContext(LetGoOfEndContext)
  useLayoutEffect(() => {
    const content = contentRef.current
    if (!content) return
    const measure = () => {
      const height = content.offsetHeight
      // A pane that isn't shown says nothing about the text.
      if (height === 0) return
      const isLong = height >= FOLDED_REM * 2 * remPx()
      setLong(isLong)
      return isLong
    }
    // On the element too, not only with the next draw: in this commit the list
    // measures the row and may land a jump by it.
    if (measure()) foldRef.current?.setAttribute('data-folded', '')
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => {
      measure()
    })
    observer.observe(content)
    return () => observer.disconnect()
  }, [])
  // The chat's own search has a hit in here, and scrolls to it by itself.
  useLayoutEffect(() => {
    const fold = foldRef.current
    const onOpen = () => setOpen(true)
    fold?.addEventListener(OPEN, onOpen)
    return () => fold?.removeEventListener(OPEN, onOpen)
  }, [])
  const folded = long && !open
  // Opened first: a chat that fitted its pane has an end to let go of only now.
  const show = () => {
    flushSync(() => setOpen(true))
    letGoOfEnd()
  }
  // The button is at the end of what goes away. It stays under the pointer, or
  // the person would find themselves far down the chat.
  const hide = () => {
    const top = () => buttonRef.current?.getBoundingClientRect().top ?? 0
    const was = top()
    flushSync(() => setOpen(false))
    foldRef.current?.closest('[data-message-list]')?.scrollBy(0, top() - was)
  }
  return (
    <>
      <div
        ref={foldRef}
        className="chat-user-fold"
        data-folded={folded ? '' : undefined}
        // Nobody can scroll in here but the browser itself, when its search
        // or the Tab key reaches something that is folded away.
        onScroll={(event) => {
          const fold = event.currentTarget
          const by = fold.scrollTop
          if (!folded || by === 0) return
          // Before it opens: open it can't be scrolled, and the browser would
          // remember this for when it's folded again.
          fold.scrollTop = 0
          show()
          // The hit is that much further down now. Two frames on, when the
          // list has seen the new height: it would correct for it as well.
          const list = fold.closest('[data-message-list]')
          requestAnimationFrame(() =>
            requestAnimationFrame(() => list?.scrollBy(0, by)),
          )
        }}
      >
        <div ref={contentRef}>{children}</div>
      </div>
      {long ? (
        <div className="mt-1.5 flex justify-end">
          <Button
            ref={buttonRef}
            type="button"
            variant="quiet"
            size="sm"
            aria-expanded={open}
            onClick={open ? hide : show}
          >
            {open ? 'Show less' : 'Show full message'}
          </Button>
        </div>
      ) : null}
    </>
  )
}
