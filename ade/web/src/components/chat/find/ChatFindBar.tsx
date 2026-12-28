/*
 * The bar is T3 Code's (https://github.com/pingdotgg/t3code, commit
 * a8c6b102f7541d272ce7facf9d161c5715225a38, `ThreadFindBar.tsx`). Copyright (c)
 * 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { ChevronDown, ChevronUp, X } from '@iii-workers/icons'
import {
  type KeyboardEvent,
  type RefObject,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from '@/components/shadcn/input-group'
import { Button } from '@/components/ui/Button'
import { IconButton } from '@/components/ui/IconButton'
import { MOBILE_LAYOUT_QUERY, useMediaQuery } from '@/hooks/use-media-query'
import { bindingMatchesEvent } from '@/lib/keybindings/bindings'
import { cn } from '@/lib/utils'
import type { useChatFind } from './use-chat-find'

export function ChatFindBar({
  find,
  listRef,
  onEscape,
}: {
  find: ReturnType<typeof useChatFind>
  /** The chat, whose list takes the focus when nothing had it. */
  listRef: RefObject<HTMLElement | null>
  /** Closed by the key: the person wants back to where they were. */
  onEscape: () => void
}) {
  const inputRef = useRef<HTMLInputElement>(null)
  const cameFrom = useRef<Element | null>(null)
  const { focusRequest, index, total, counting, failed, visit } = find
  const size = useMediaQuery(MOBILE_LAYOUT_QUERY) ? 'touch' : 'xs'
  // biome-ignore lint/correctness/useExhaustiveDependencies: the key pressed again takes the focus back to the bar.
  useLayoutEffect(() => {
    if (!document.activeElement?.closest('[data-chat-find]')) {
      cameFrom.current = document.activeElement
    }
    inputRef.current?.focus()
    inputRef.current?.select()
  }, [focusRequest])

  const typed = find.query.trim() !== ''
  const count = !typed
    ? ''
    : total === 0
      ? counting
        ? 'Searching…'
        : 'No results'
      : `${index + 1} of ${total}${counting ? '+' : ''}`
  const note =
    failed === 'search'
      ? 'Older messages couldn’t be searched.'
      : failed === 'load'
        ? 'The older messages couldn’t be loaded.'
        : typed && find.loadedOnly
          ? 'Older messages aren’t searched: that needs a newer session-manager.'
          : null

  // Said once for a search or a step, when it has settled: not with every
  // word of an answer that is being written.
  const [said, setSaid] = useState('')
  // biome-ignore lint/correctness/useExhaustiveDependencies: what is said is the count at that moment.
  useEffect(() => {
    if (!counting) setSaid(count)
  }, [visit, counting, typed])

  const leave = () => {
    find.close()
    const from = cameFrom.current
    const list = listRef.current?.querySelector('[data-message-list]')
    const next =
      from?.isConnected && from !== from.ownerDocument.body ? from : list
    if (next instanceof HTMLElement) next.focus({ preventScroll: true })
  }
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.nativeEvent.isComposing) return
    if (event.key === 'Escape') {
      event.preventDefault()
      event.stopPropagation()
      onEscape()
      leave()
    } else if (event.key === 'Enter' && event.target === inputRef.current) {
      event.preventDefault()
      find.step(event.shiftKey ? -1 : 1)
    } else if (
      bindingMatchesEvent('Mod+G', event.nativeEvent) ||
      bindingMatchesEvent('Mod+Shift+G', event.nativeEvent)
    ) {
      // Also with no hit: or the browser opens its own search over this one.
      event.preventDefault()
      event.stopPropagation()
      find.step(event.shiftKey ? -1 : 1)
    } else if (event.repeat && event.key.toLowerCase() === 'f') {
      // Still held from opening the bar: not yet the browser's own search.
      if (event.metaKey || event.ctrlKey) event.preventDefault()
    }
  }

  return (
    <search
      aria-label="Find in chat"
      aria-busy={counting}
      data-chat-find=""
      onKeyDown={onKeyDown}
      className="absolute top-3 right-3 z-20 w-88 max-w-[calc(100%-1.5rem)] rounded-field bg-popover shadow-md"
    >
      <InputGroup>
        <InputGroupInput
          ref={inputRef}
          value={find.query}
          aria-label="Find in chat"
          placeholder="Find in chat"
          maxLength={200}
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => find.setQuery(event.target.value)}
        />
        <InputGroupAddon align="inline-end">
          <span
            aria-hidden
            data-chat-find-count=""
            className={cn(
              'text-xs tabular-nums',
              typed && !counting && total === 0
                ? 'text-alert'
                : 'text-ink-faint',
            )}
          >
            {count}
          </span>
          <span role="status" className="sr-only">
            {said}
          </span>
          <IconButton
            label="Previous result"
            size={size}
            aria-disabled={total === 0}
            onClick={() => find.step(-1)}
          >
            <ChevronUp className="size-4" />
          </IconButton>
          <IconButton
            label="Next result"
            size={size}
            aria-disabled={total === 0}
            onClick={() => find.step(1)}
          >
            <ChevronDown className="size-4" />
          </IconButton>
          <IconButton label="Close" size={size} onClick={leave}>
            <X className="size-4" />
          </IconButton>
        </InputGroupAddon>
      </InputGroup>
      {note ? (
        <div
          role="status"
          className="flex items-center gap-2 px-3 py-1.5 text-xs text-ink-faint"
        >
          <span className="min-w-0 flex-1">{note}</span>
          {failed ? (
            <Button size="sm" variant="quiet" onClick={find.retry}>
              Retry
            </Button>
          ) : null}
        </div>
      ) : null}
    </search>
  )
}
