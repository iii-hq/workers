import {
  GitBranch,
  GitPullRequest,
  Loader2,
  MessageSquare,
  Search,
  SearchX,
  X,
} from '@iii-workers/icons'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { HarnessMark } from '@/components/chat/HarnessMark'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { hideSideChats } from '@/lib/chat-aside'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import {
  DEFAULT_HARNESS_ID,
  harnessEntry,
  useHarnessCatalog,
} from '@/lib/harnesses'
import { focusSnippet } from '@/lib/palette/chat-search'
import { withUnlistedChats } from '@/lib/palette/unlisted-chats'
import {
  getSession,
  type SessionSearchHit,
  searchSessions,
  type TextRange,
} from '@/lib/sessions/api'
import { shortAge } from '@/lib/short-age'
import { cn } from '@/lib/utils'
import type { Conversation } from '@/types/chat'

/** As many as `session::search` gives: side chats are taken out afterwards. */
const HITS = 100
const TYPING_MS = 180
/** Two lines of the row: enough before the match to read it in its sentence. */
const SNIPPET_LEAD = 32

interface ChatResult {
  id: string
  title: string
  titleRanges: readonly TextRange[]
  updatedAt: number
  /** Null for a chat the list does not hold: the search doesn't say. */
  harness: string | null
  snippet?: { text: string; ranges: readonly TextRange[] }
  pullRequest?: string
  branch?: string
}

interface ChatResults {
  query: string
  rows: ChatResult[]
  /** Chats that match and could not be read. */
  unread: number
  /** The engine did not answer: these are the titles on hand. */
  failed?: boolean
}

/** The chats on hand whose title has the words, until the engine answers. */
function titleResults(
  conversations: readonly Conversation[],
  query: string,
): ChatResult[] {
  const wanted = query.toLowerCase()
  return hideSideChats([...conversations])
    .filter((chat) => !chat.draft)
    .flatMap((chat) => {
      const at = chat.title.toLowerCase().indexOf(wanted)
      if (at === -1) return []
      return [
        {
          id: chat.id,
          title: chat.title,
          titleRanges: [[at, at + wanted.length]] as TextRange[],
          updatedAt: chat.updatedAt,
          harness: chat.harness ?? DEFAULT_HARNESS_ID,
        },
      ]
    })
}

function resultOf(
  hit: SessionSearchHit,
  title: string,
  updatedAt: number,
  harness: string | null,
): ChatResult {
  const pr = hit.pull_request
  return {
    id: hit.session_id,
    title: title || 'untitled chat',
    // The list may show a title the engine has not stored yet; the ranges
    // only fit the one they were measured on.
    titleRanges: title === hit.title ? (hit.title_ranges ?? []) : [],
    updatedAt,
    harness,
    snippet: hit.snippet
      ? focusSnippet(hit.snippet.text, hit.snippet.ranges, SNIPPET_LEAD)
      : undefined,
    pullRequest: pr ? `${pr.repo}#${pr.number}` : undefined,
    branch: hit.branch ?? undefined,
  }
}

/** `session::search` for the page: what was said in every chat, and where. */
function useChatSearch(
  query: string,
  conversations: readonly Conversation[],
  live: boolean,
): { results: ChatResults | null; searching: boolean } {
  const [results, setResults] = useState<ChatResults | null>(null)
  // Read when an answer lands: the list changes with every token a chat
  // streams, and the search must not start over each time.
  const held = useRef(conversations)
  held.current = conversations
  useEffect(() => {
    if (!query || !live) return
    const abort = new AbortController()
    const timer = setTimeout(async () => {
      try {
        const hits = await searchSessions(query, { limit: HITS })
        if (abort.signal.aborted) return
        const all = held.current
        const byId = new Map(all.map((chat) => [chat.id, chat]))
        const shown = hideSideChats([...all]).filter((chat) => !chat.draft)
        const { chats, unread } = await withUnlistedChats(
          hits,
          {
            shown: new Map(
              shown.map(({ id, title, updatedAt }) => [
                id,
                { id, title, updatedAt },
              ]),
            ),
            ids: new Set(byId.keys()),
          },
          getSession,
          abort.signal,
        )
        if (abort.signal.aborted) return
        const rows = hits.flatMap((hit) => {
          const chat = chats.get(hit.session_id)
          if (!chat) return []
          const own = byId.get(chat.id)
          const harness = own ? (own.harness ?? DEFAULT_HARNESS_ID) : null
          return [resultOf(hit, chat.title, chat.updatedAt, harness)]
        })
        // An engine without the search answers nothing: titles still count.
        setResults({
          query,
          rows: rows.length > 0 ? rows : titleResults(all, query),
          unread,
        })
      } catch {
        if (!abort.signal.aborted)
          setResults({
            query,
            rows: titleResults(held.current, query),
            unread: 0,
            failed: true,
          })
      }
    }, TYPING_MS)
    return () => {
      abort.abort()
      clearTimeout(timer)
    }
  }, [query, live])
  if (!query) return { results: null, searching: false }
  if (results?.query === query) return { results, searching: false }
  const onHand = titleResults(conversations, query)
  return {
    // While the next answer is on its way the last one stays, so the page
    // doesn't blink at every letter.
    results: results?.rows.length
      ? results
      : onHand.length > 0
        ? { query, rows: onHand, unread: 0 }
        : null,
    searching: live,
  }
}

/** The words that matched, marked. */
function Marked({
  text,
  ranges,
}: {
  text: string
  ranges: readonly (readonly [number, number])[]
}) {
  const parts: ReactNode[] = []
  let at = 0
  for (const [start, end] of ranges) {
    if (start < at || end <= start) continue
    parts.push(
      text.slice(at, start),
      <mark
        key={start}
        className="rounded-xs bg-surface-active font-medium text-ink"
      >
        {text.slice(start, end)}
      </mark>,
    )
    at = end
  }
  return (
    <>
      {parts}
      {text.slice(at)}
    </>
  )
}

/**
 * Searching the chats, as the list's own page on a phone: the field where
 * the title was, and under it every chat whose title or messages have the
 * words, each with the line that says why it was found.
 */
export function ChatSearch({
  conversations,
  live,
  onSelect,
  onCancel,
}: {
  conversations: readonly Conversation[]
  /** The engine can be asked; without it, only titles on hand. */
  live: boolean
  onSelect: (id: string) => void
  onCancel: () => void
}) {
  const [text, setText] = useState('')
  const field = useRef<HTMLInputElement>(null)
  const query = text.trim()
  const { results, searching } = useChatSearch(query, conversations, live)
  const caps = useKnownChatCapabilities()
  const catalog = useHarnessCatalog(caps.harnesses)
  useEffect(() => field.current?.focus(), [])
  const clear = () => {
    setText('')
    field.current?.focus()
  }
  const none =
    query !== '' &&
    !searching &&
    !results?.rows.length &&
    !results?.failed &&
    !results?.unread
  return (
    <search className="flex min-h-0 flex-1 flex-col">
      <div className="app-safe-top flex min-h-14 shrink-0 items-center gap-1 border-b border-edge pr-1 pl-4">
        <div className="flex min-w-0 flex-1 items-center rounded-lg border border-input bg-field pl-3 focus-within:border-ink-faint">
          <Search aria-hidden className="size-4.5 shrink-0 text-ink-faint" />
          <input
            ref={field}
            type="text"
            value={text}
            aria-label="Search chats"
            placeholder="Search titles and messages"
            autoComplete="off"
            autoCapitalize="none"
            enterKeyHint="search"
            onChange={(event) => setText(event.currentTarget.value)}
            onKeyDown={(event) => {
              if (event.key === 'Escape') onCancel()
              // The results are on show already: put the keyboard away.
              if (event.key === 'Enter') event.currentTarget.blur()
            }}
            className="h-11 min-w-0 flex-1 bg-transparent px-2.5 text-base text-ink outline-none placeholder:text-ink-faint"
          />
          {searching ? (
            <Loader2
              aria-hidden
              className="mr-1 size-4 shrink-0 animate-spin text-ink-faint motion-reduce:animate-none"
            />
          ) : null}
          {text ? (
            <IconButton
              label="Clear search"
              size="touch"
              tooltip={false}
              onClick={clear}
            >
              <X aria-hidden className="size-4.5" />
            </IconButton>
          ) : null}
        </div>
        <Button variant="ghost" size="touch" onClick={onCancel}>
          Cancel
        </Button>
      </div>
      <div role="status" className="sr-only">
        {none
          ? `No results for ${query}`
          : results && !searching
            ? `${results.rows.length} ${results.rows.length === 1 ? 'chat' : 'chats'}`
            : ''}
      </div>
      {none ? (
        <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 px-8 pb-16 text-center">
          <SearchX aria-hidden className="size-6 text-ink-faint" />
          <p className="text-lg font-semibold text-balance text-ink">
            No results for “{query}”
          </p>
          <p className="text-base text-balance text-ink-faint">
            Search looks in chat titles and messages. Check the spelling or try
            fewer words.
          </p>
          <Button variant="secondary" size="touch" onClick={clear}>
            Clear search
          </Button>
        </div>
      ) : (
        <ul className="min-h-0 flex-1 overflow-y-auto overscroll-contain py-2">
          {results?.rows.map((row) => (
            <li key={row.id}>
              <Pressable
                data-search-hit={row.id}
                onClick={() => onSelect(row.id)}
                className={cn(
                  'flex min-h-16 w-full gap-3 px-4 py-2.5 text-left active:bg-surface-hover',
                  row.snippet ? 'items-start' : 'items-center',
                )}
              >
                <span className="flex size-9 shrink-0 items-center justify-center rounded-md border border-edge bg-card">
                  {row.harness ? (
                    <HarnessMark
                      harness={harnessEntry(catalog, row.harness)}
                      className="size-4.5"
                    />
                  ) : (
                    <MessageSquare aria-hidden className="size-4.5" />
                  )}
                </span>
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="flex items-baseline gap-2">
                    <span className="min-w-0 flex-1 truncate text-base leading-5.25 font-medium text-ink">
                      <Marked text={row.title} ranges={row.titleRanges} />
                    </span>
                    <span className="shrink-0 text-body text-ink-faint tabular-nums">
                      {shortAge(row.updatedAt)}
                    </span>
                  </span>
                  <Reason row={row} />
                </span>
              </Pressable>
            </li>
          ))}
          {results?.failed ? (
            <li role="alert" className="px-4 py-3 text-sm text-ink-faint">
              Couldn’t search the messages. These are the chats whose title
              matches.
            </li>
          ) : null}
          {results?.unread ? (
            <li className="px-4 py-3 text-sm text-ink-faint">
              {results.unread === 1
                ? 'Couldn’t load a matching chat.'
                : `Couldn’t load ${results.unread} matching chats.`}
            </li>
          ) : null}
        </ul>
      )}
    </search>
  )
}

/** Why a chat was found, when its title doesn't say. */
function Reason({ row }: { row: ChatResult }) {
  if (row.snippet) {
    return (
      <span className="line-clamp-2 text-sm leading-5 wrap-anywhere text-ink-faint">
        <Marked text={row.snippet.text} ranges={row.snippet.ranges} />
      </span>
    )
  }
  const Icon = row.pullRequest ? GitPullRequest : GitBranch
  const name = row.pullRequest ?? row.branch
  if (!name) return null
  return (
    <span className="flex min-w-0 items-center gap-1.5 text-ink-faint">
      <Icon aria-hidden className="size-4 shrink-0" />
      <span className="truncate font-mono text-body">{name}</span>
    </span>
  )
}
