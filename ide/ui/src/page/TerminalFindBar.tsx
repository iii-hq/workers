import { IconButton, SearchField } from '@iii-dev/console-ui'
import { ChevronDown, ChevronUp, X } from '@iii-workers/icons'
import { type KeyboardEvent, useEffect, useRef, useState } from 'react'
import type { TerminalSession } from './terminal-session'

type Result = ReturnType<TerminalSession['find']>

/** `3/12`, `0/0` for none, and words where the terminal can't be searched. */
export function findCount(query: string, result: Result | undefined): string {
  if (query === '' || result === undefined) return ''
  if (result === null) return "Can't search here"
  return `${result.index + 1}/${result.total}`
}

/**
 * T3 Code's find bar for a terminal: Enter and Shift+Enter step through the
 * matches, the newest first, and Escape gives the keyboard back to the terminal.
 */
export function TerminalFindBar({
  session,
  focusId,
  onClose,
}: {
  session: Pick<TerminalSession, 'find' | 'endFind' | 'focus'>
  /** Grows with every press of the shortcut: an open bar is focused again. */
  focusId: number
  onClose: () => void
}) {
  const [query, setQuery] = useState('')
  const [result, setResult] = useState<Result>()
  const inputRef = useRef<HTMLInputElement>(null)
  // biome-ignore lint/correctness/useExhaustiveDependencies: each press focuses the field again.
  useEffect(() => {
    inputRef.current?.focus()
    inputRef.current?.select()
  }, [focusId])
  const { endFind } = session
  useEffect(() => endFind, [endFind])

  const change = (next: string) => {
    setQuery(next)
    setResult(session.find(next, 'newest'))
  }
  const step = (forward: boolean) => {
    if (query !== '') setResult(session.find(query, forward ? 'next' : 'previous'))
  }
  // Captured: the field's own Escape only empties it.
  const onKeyDown = (event: KeyboardEvent) => {
    // Safari ends a composition before the Enter that confirms it: code 229.
    if (event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return
    if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      onClose()
      session.focus()
    } else if (event.key === 'Enter' && event.target === inputRef.current) {
      event.preventDefault()
      event.stopPropagation()
      step(!event.shiftKey)
    }
  }
  const none = !result || result.total === 0
  // Not without a match: each step searches again, and it may have been printed since.
  const idle = query === '' || result === null
  return (
    <search className="shui-terminal-find" aria-label="Find in the terminal" onKeyDownCapture={onKeyDown}>
      <SearchField
        ref={inputRef}
        value={query}
        onChange={change}
        aria-label="Find in the terminal"
        placeholder="Find in the terminal"
        maxLength={200}
        spellCheck={false}
        autoComplete="off"
      />
      <span className="shui-terminal-find-count" aria-live="polite" data-none={(query !== '' && none) || undefined}>
        {findCount(query, result)}
      </span>
      <IconButton size="xs" label="Previous match" disabled={idle} onClick={() => step(false)}>
        <ChevronUp aria-hidden />
      </IconButton>
      <IconButton size="xs" label="Next match" disabled={idle} onClick={() => step(true)}>
        <ChevronDown aria-hidden />
      </IconButton>
      <IconButton
        size="xs"
        label="Close find"
        onClick={() => {
          onClose()
          session.focus()
        }}
      >
        <X aria-hidden />
      </IconButton>
    </search>
  )
}
