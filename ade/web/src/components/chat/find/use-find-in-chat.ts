import { lazy, useCallback, useEffect, useState } from 'react'
import type { ChatHit } from '@/lib/chat-requests'
import type { FindMarks } from './use-chat-find'

const load = () => import('./ChatFind')
const nothing = () => ({ default: () => null })

/* Nobody searches before a chat is there: the console opens without it. */
export const ChatFind = lazy(() =>
  load().then((module) => ({ default: module.ChatFind }), nothing),
)
export const FindInList = lazy(() =>
  load().then((module) => ({ default: module.FindInList }), nothing),
)

/** The chat itself comes first. */
const LOAD_AFTER_MS = 1_000

interface Found {
  open: boolean
  marks: FindMarks | null
}

const CLOSED: Found = { open: false, marks: null }

/**
 * What a chat has to know of its search before the search is loaded: that
 * somebody asked for it, and then what it found. With messages to search, it is
 * loaded ahead of the key, which the person goes on typing after.
 */
export function useFindInChat(hasMessages: boolean) {
  /** A new one each time, also for the same message again. */
  const [asked, setAsked] = useState<{ hit?: ChatHit } | null>(null)
  const [found, onFound] = useState(CLOSED)
  useEffect(() => {
    if (!hasMessages) return
    const timer = setTimeout(() => void load().catch(() => {}), LOAD_AFTER_MS)
    return () => clearTimeout(timer)
  }, [hasMessages])
  /** Opens it, at the first hit in one message if that is asked for. */
  const show = useCallback((hit?: ChatHit) => setAsked({ hit }), [])
  return { asked, onFound, show, open: found.open, marks: found.marks }
}

export type FindInChat = ReturnType<typeof useFindInChat>
