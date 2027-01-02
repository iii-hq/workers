// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
// Changed for ADE.

/**
 * Keeps the composer's `@` menu open across the spaces in a name. An editor
 * finds a one-word `@query` by itself; what is typed on after it stays a
 * search only as long as a result's name still contains all of it.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { fullText, type MentionCandidate } from '@/lib/mention-search'
import { matchingProviders, PROVIDER_MIN_QUERY, SCOPED_RE } from './menu'
import type { MentionProvidersSnapshot } from './providers'
import type { ProviderResults } from './search'

/** A typed `@query`, in the shape a typeahead's trigger function returns. */
export interface AtMatch {
  leadOffset: number
  matchingString: string
  replaceableString: string
}

export interface AtTrigger extends AtMatch {
  /** What to search for while no result shows that the text, typed on
   * across a space, is still a name. */
  searchQuery?: string
}

export interface AtCaret {
  /** Tells one text block from the next. */
  block: string | number
  /** The block's whole text, also what stands after the caret. */
  text: string
  caret: number
}

export interface AtSnapshot extends AtCaret {
  trigger: AtTrigger
}

// A space right after the `@` is prose, as in `meet @ 5pm`.
const BOUNDARY = /^\s|[\n\r\t\uFFFC@]/u
/** `My File.ts:12` already names a line: no file is left to search for.
 *  `Standup 10:30` is a name with a time in it. */
const LINE_REFERENCE = /(?:\.[\w-]+|\/[^\s:]*):\d+(?:-\d+)?[^\w/\\]*$/u
/** What the one-word pattern doesn't take, so it may be prose. */
const PAST_ONE_WORD = /[\s()]/u

/**
 * The trigger at the caret. `direct` is what the editor's own pattern finds
 * there; without it an open search goes on while text is typed at its end.
 * Never scans back through prose to reopen an `@`.
 */
export function continueAtTrigger(
  direct: AtMatch | null,
  at: AtCaret,
  previous: AtSnapshot | null,
): AtTrigger | null {
  const { text, caret } = at
  const before = previous?.block === at.block ? previous : null
  if (before?.text === text && before.caret === caret) return before.trigger
  if (direct) return direct
  // The same text means that only the caret moved, away from the search.
  if (!before || before.text === text) return null

  const active = before.trigger
  const start = active.leadOffset
  if (caret <= start || !text.startsWith(before.text.slice(0, start + 1))) {
    return null
  }
  const query = text.slice(start + 1, caret)
  if (
    BOUNDARY.test(query) ||
    LINE_REFERENCE.test(query) ||
    // `@worker:text` ends where its own pattern ends.
    SCOPED_RE.test(query) ||
    (text[start - 1] === '(' &&
      query.split(')').length > query.split('(').length)
  ) {
    return null
  }
  const wordsStayed =
    active.searchQuery === undefined &&
    active.matchingString.startsWith(finishedWords(query))
  return {
    leadOffset: start,
    matchingString: query,
    replaceableString: `@${query}`,
    ...(wordsStayed ? {} : { searchQuery: atSearchQuery(active) }),
  }
}

/** The query up to and including its last space. */
function finishedWords(query: string): string {
  return /^.*\s/su.exec(query)?.[0] ?? ''
}

function atSearchQuery(trigger: AtTrigger): string {
  return trigger.searchQuery ?? trigger.matchingString
}

// Lowercase Latin letters that NFKD leaves whole or splits with a spacing mark.
const LATIN_FOLDS: Record<string, string> = {
  ß: 'ss',
  æ: 'ae',
  œ: 'oe',
  ø: 'o',
  đ: 'd',
  ð: 'd',
  þ: 'th',
  ħ: 'h',
  ı: 'i',
  ĸ: 'q',
  ł: 'l',
  ŀ: 'l',
  ŉ: 'n',
  ŋ: 'n',
  ŧ: 't',
}

/** Without capitals, Latin accents and kinds of apostrophe. Spaces count. */
function foldName(text: string): string {
  return text
    .toLowerCase()
    .normalize('NFC')
    .replace(/\p{Script=Latin}\p{M}*/gu, (letter) =>
      (LATIN_FOLDS[letter] ?? letter)
        .normalize('NFKD')
        .replace(/[\u0300-\u036f]/g, ''),
    )
    .replace(/ς/g, 'σ')
    .replace(/[\u2018\u2019]/g, "'")
}

function containing(text: string): (name: string) => boolean {
  const typed = foldName(text)
  return (name) => foldName(name).includes(typed)
}

/**
 * Tells a name with spaces from prose. The searches are fuzzy enough to
 * match almost any sentence, so past one word only a name that contains the
 * whole typed text fits. Results are capped, so one more word is searched
 * before the search ends (`trigger: null`) because none contains the
 * finished words.
 */
export function settleAtSearch({
  trigger,
  names,
  pending,
}: {
  trigger: AtTrigger | null
  /** What the current search found, or the one before it while `pending`. */
  names: readonly string[]
  pending: boolean
}): { trigger: AtTrigger | null; fits: (name: string) => boolean } {
  if (!trigger || !PAST_ONE_WORD.test(trigger.matchingString)) {
    return { trigger, fits: () => true }
  }
  const query = trigger.matchingString
  const fits = containing(query)
  if (trigger.searchQuery === undefined) return { trigger, fits }
  const finished = finishedWords(query)
  if (names.some(containing(finished))) {
    return { trigger: { ...trigger, searchQuery: undefined }, fits }
  }
  // The running search goes on for the text before the space: one that
  // started over with every word would never answer somebody who types on.
  if (pending) return { trigger, fits }
  const { searchQuery } = trigger
  if (
    !searchQuery.startsWith(finished) &&
    !names.some(containing(finishedWords(searchQuery)))
  ) {
    return { trigger: null, fits }
  }
  return {
    trigger:
      query === finished || query === searchQuery
        ? trigger
        : { ...trigger, searchQuery: query },
    fits,
  }
}

/** The open `@` search of one editor. */
export function useAtTrigger() {
  const [trigger, setTrigger] = useState<AtTrigger | null>(null)
  // An edit can come before React has rendered the last one.
  const lastRef = useRef<AtSnapshot | null>(null)

  /** After every edit and caret move, with what the editor's pattern finds. */
  const follow = useCallback((direct: AtMatch | null, at: AtCaret) => {
    const next = continueAtTrigger(direct, at, lastRef.current)
    lastRef.current = next && { ...at, trigger: next }
    setTrigger(next)
    return next
  }, [])

  /** Takes the trigger its results led to, unless an edit came first. */
  const settle = useCallback((from: AtTrigger, to: AtTrigger | null) => {
    const last = lastRef.current
    if (last?.trigger !== from) return
    lastRef.current = to && { ...last, trigger: to }
    setTrigger(to)
  }, [])

  /** The open search, when `text` is what stands up to the caret now. */
  const openIn = useCallback((text: string) => {
    const last = lastRef.current
    return last?.text.slice(0, last.caret) === text ? last.trigger : null
  }, [])

  /** The menu was closed: text typed on doesn't open it again. */
  const drop = useCallback(() => {
    lastRef.current = null
    setTrigger(null)
  }, [])

  return {
    trigger,
    /** What to search for; `null` = the menu is closed. */
    searchQuery: trigger && atSearchQuery(trigger),
    follow,
    settle,
    openIn,
    drop,
  }
}

/**
 * Which of the names found for `searchQuery` the menu may offer for the
 * typed text. Ends the search once none can be meant.
 */
export function useAtNames(
  { trigger, searchQuery, settle }: ReturnType<typeof useAtTrigger>,
  {
    providers,
    catalog,
    results,
    loading,
  }: {
    providers: MentionProvidersSnapshot
    /** Functions and files, before paging. */
    catalog: readonly MentionCandidate[]
    results: ReadonlyMap<string, ProviderResults>
    /** The file search is running. */
    loading: boolean
  },
): (name: string) => boolean {
  const settled = useMemo(() => {
    const search = searchQuery?.trim() ?? ''
    const names = [
      ...catalog.map(fullText),
      ...matchingProviders(search, providers.providers).flatMap((provider) => [
        provider.name,
        provider.label,
      ]),
      ...[...results.values()].flatMap(({ items }) =>
        items.map((item) => item.label),
      ),
    ]
    const pending =
      loading ||
      providers.status === 'loading' ||
      (search.length >= PROVIDER_MIN_QUERY &&
        // A provider without an entry has not been asked yet.
        providers.providers.some(
          (provider) => results.get(provider.name)?.loading !== false,
        ))
    return settleAtSearch({ trigger, names, pending })
  }, [trigger, searchQuery, providers, catalog, results, loading])

  useEffect(() => {
    if (trigger && settled.trigger !== trigger) settle(trigger, settled.trigger)
  }, [trigger, settled, settle])

  return settled.fits
}
