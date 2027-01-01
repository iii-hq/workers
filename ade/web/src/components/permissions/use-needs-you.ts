import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import type { AskAnswer, AskEntry, AskReply } from '@/lib/backend/ask-entries'
import { takesAnswer } from '@/lib/backend/ask-entries'
import type { ChatBackend } from '@/lib/backend/types'
import { questionCardsIn } from '@/lib/chat-activity'
import { errText } from '@/lib/errors'
import type { Message } from '@/types/chat'
import type { FilesystemAccessAction } from './FilesystemAccessPrompt'
import {
  askNeedKey,
  type CallNeed,
  denialOf,
  type Need,
  needShape,
  needsOf,
  needWords,
} from './needs-you'

/** What the person decides about one request. */
type NeedDecision =
  | { kind: 'allow-once' }
  /** `value` of the `AlwaysOption` they agreed to. */
  | { kind: 'always'; value: string }
  | { kind: 'deny'; reason?: string }
  | { kind: 'answers'; answers: readonly AskAnswer[] }
  | { kind: 'let-agent-decide' }

interface NeedStatus {
  /** The words on the button that was pressed. */
  action: string
  /** Absent while it is on its way. */
  error?: string
}

/** What a held call's answer runs: ChatView's own handlers, which also keep
 *  the grants in step and say the outcome to a screen reader. */
export interface CallHandlers {
  resolve?: (
    need: CallNeed,
    decision: 'allow' | 'deny',
    reason?: string,
  ) => Promise<void>
  always?: (need: CallNeed) => Promise<void>
  folder?: (
    need: CallNeed,
    action: FilesystemAccessAction,
    reason?: string,
  ) => Promise<void>
}

interface NeedsYouOptions {
  backend: Pick<
    ChatBackend,
    'askEntries' | 'answerAsk' | 'retryAskRelay' | 'onAskChanged'
  >
  sessionId: string
  messages: readonly Message[]
  /** The chat waits on the person: a change is a turn boundary, which reads
   *  the cards again. */
  waitingOnAnswer: boolean
  calls: CallHandlers
  /** Sends the person's words as their next message, queued while the agent
   *  works. */
  sendMessage?: (text: string) => void
  /** Says something to a screen reader. */
  announce: (text: string) => void
  /** The name of the sub-agent whose chat made a call, when it is not this
   *  one's. */
  subagentOf: (sessionId: string) => string | null
}

export interface NeedsYou {
  sessionId: string
  needs: readonly Need[]
  /** The request the bar answers. */
  active: Need | null
  /** Its place among them, from 0. */
  index: number
  select: (key: string) => void
  /** Who asks, when it is not the chat's own agent. */
  whoAsks: (need: Need) => string | null
  /** What became of the last answer to this request; absent before one. */
  statusOf: (key: string) => NeedStatus | undefined
  /** Whether this request can be answered from here at all. */
  canAnswer: (need: Need) => boolean
  /** Whether a denial can carry the person's words, one way or the other. */
  canSayWhy: (need: Need) => boolean
  answer: (need: Need, decision: NeedDecision) => Promise<void>
  /** The harness's own record of a card, open or settled. */
  entryOf: (questionId: string) => AskEntry | undefined
  /** Hands an answer that never reached Claude Code to it again. */
  retryRelay?: (entry: AskEntry) => Promise<void>
}

const NO_ENTRIES: readonly AskEntry[] = []

/** The words on the button a decision came from. */
function decisionLabel(decision: NeedDecision): string {
  switch (decision.kind) {
    case 'allow-once':
      return 'Allow once'
    case 'always':
      return 'Always allow'
    case 'deny':
      return 'Deny'
    case 'let-agent-decide':
      return 'Let the agent decide'
    case 'answers':
      return 'Send'
  }
}

/** What a decision is, as a card's answer. A choice is always one of the
 *  labels the card itself carries, never words of this console. */
function replyFor(
  entry: AskEntry,
  decision: NeedDecision,
  asWords: boolean,
): AskReply {
  const header = entry.questions[0].header
  const labelled = (kinds: readonly string[]) => {
    const label = [
      ...(entry.permission?.choices ?? []),
      ...(entry.heldMessage?.choices ?? []),
    ].find((choice) => kinds.includes(choice.kind))?.label
    if (!label) throw new Error('This request has no such answer.')
    return { answers: [{ header, choice: label }] }
  }
  switch (decision.kind) {
    case 'allow-once':
      return labelled(['allow_once', 'deliver'])
    case 'always':
      return { answers: [{ header, choice: decision.value }] }
    case 'deny':
      return decision.reason && asWords
        ? { answers: [{ header, other: decision.reason }] }
        : labelled(['deny', 'decline'])
    case 'let-agent-decide':
      return { letAgentDecide: true }
    case 'answers':
      return { answers: decision.answers }
  }
}

/** The cards of a chat, read again on every event about one. */
function useAskEntries(
  backend: NeedsYouOptions['backend'],
  sessionId: string,
  trigger: unknown,
) {
  const [read, setRead] = useState<{
    sessionId: string
    entries: readonly AskEntry[]
  } | null>(null)
  const { askEntries, onAskChanged } = backend
  const requestRef = useRef(0)
  const refresh = useCallback(async () => {
    if (!askEntries) return
    const mine = ++requestRef.current
    try {
      const entries = await askEntries(sessionId)
      if (mine === requestRef.current) setRead({ sessionId, entries })
    } catch {
      // What was read before still says what waits; an answer to a card that
      // settled meanwhile is refused by the harness, and says so.
    }
  }, [askEntries, sessionId])
  useEffect(() => {
    void refresh()
    const off = onAskChanged?.(sessionId, () => void refresh())
    return () => {
      // A read for the chat before this one lands nowhere.
      requestRef.current++
      off?.()
    }
  }, [refresh, onAskChanged, sessionId])
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new card in the transcript or a turn boundary is the reason to read again.
  useEffect(() => {
    void refresh()
  }, [trigger])
  const merge = useCallback(
    (entry: AskEntry) => {
      requestRef.current++
      setRead((current) => {
        const entries =
          current?.sessionId === sessionId ? current.entries : NO_ENTRIES
        const rest = entries.filter(
          (old) => old.questionId !== entry.questionId,
        )
        return { sessionId, entries: [...rest, entry] }
      })
    },
    [sessionId],
  )
  return {
    entries: read?.sessionId === sessionId ? read.entries : null,
    refresh,
    merge,
  }
}

/**
 * Everything in a chat that waits on the person, and the one way each request
 * is answered. The transcript's cards and the bar in the composer's place read
 * the same list, so they can never offer two different answers.
 */
export function useNeedsYou({
  backend,
  sessionId,
  messages,
  waitingOnAnswer,
  calls,
  sendMessage,
  announce,
  subagentOf,
}: NeedsYouOptions): NeedsYou {
  const cards = useMemo(() => questionCardsIn(messages), [messages])
  const cardKey = cards.map((card) => card.questionId).join('\n')
  const { entries, refresh, merge } = useAskEntries(
    backend,
    sessionId,
    `${cardKey}\n${waitingOnAnswer}`,
  )
  // biome-ignore lint/correctness/useExhaustiveDependencies: keyed by the cards, not by every token that lands.
  const rows = useMemo(
    () => new Map(cards.map((card) => [card.questionId, card.messageId])),
    [cardKey],
  )
  const canAnswerAsks = !!backend.answerAsk
  const listed = useMemo(
    () => needsOf(messages, canAnswerAsks ? (entries ?? []) : [], rows),
    [messages, canAnswerAsks, entries, rows],
  )
  // The same list while the same requests wait: a streaming answer elsewhere
  // in the chat must not redraw the bar under a finger.
  const listedRef = useRef<readonly Need[]>(listed)
  const needs = useMemo(() => {
    const before = listedRef.current
    const same =
      before.length === listed.length &&
      before.every((need, i) => {
        const now = listed[i]
        return (
          need.key === now.key &&
          need.messageId === now.messageId &&
          (need.kind === 'call'
            ? now.kind === 'call' && need.message.input === now.message.input
            : now.kind === 'ask' && need.entry === now.entry)
        )
      })
    if (!same) listedRef.current = listed
    return listedRef.current
  }, [listed])

  const [selected, setSelected] = useState<string | null>(null)
  const found = needs.findIndex((need) => need.key === selected)
  const index = needs.length === 0 ? -1 : Math.max(0, found)
  const active = needs[index] ?? null
  // The request on screen stays there: one that arrives takes its place in the
  // count, never the place of the one being read.
  const activeKey = active?.key ?? null
  useEffect(() => {
    setSelected(activeKey)
  }, [activeKey])

  const [statuses, setStatuses] = useState<ReadonlyMap<string, NeedStatus>>(
    () => new Map(),
  )
  const sendingRef = useRef(new Set<string>())
  const setStatus = useCallback((key: string, status: NeedStatus | null) => {
    setStatuses((current) => {
      const next = new Map(current)
      if (status) next.set(key, status)
      else next.delete(key)
      return next
    })
  }, [])

  // The gate's held calls are announced as their event comes in (ChatView).
  // A card has no such event here, so a new one is said from the list; those
  // that were waiting when the chat opened are on screen already.
  const saidRef = useRef<{ sessionId: string; keys: Set<string> } | null>(null)
  useEffect(() => {
    if (!entries) return
    const open = entries.filter(takesAnswer)
    const keys = new Set(open.map(askNeedKey))
    const said = saidRef.current
    saidRef.current = { sessionId, keys }
    if (said?.sessionId !== sessionId) return
    for (const entry of open) {
      if (said.keys.has(askNeedKey(entry))) continue
      const { kind, title } = needWords({
        kind: 'ask',
        key: '',
        entry,
        askedAt: 0,
      })
      announce(`Action required: ${kind}. ${title}`)
    }
  }, [entries, sessionId, announce])

  const canAnswer = useCallback(
    (need: Need) =>
      need.kind === 'ask'
        ? canAnswerAsks
        : needShape(need) === 'folder'
          ? !!calls.folder
          : !!calls.resolve,
    [canAnswerAsks, calls],
  )

  const canSayWhy = useCallback(
    (need: Need) =>
      !!sendMessage || denialOf(need, '\u0000').with === 'decision',
    [sendMessage],
  )

  const answerCall = useCallback(
    async (need: CallNeed, decision: NeedDecision) => {
      const reason =
        decision.kind === 'deny' ? decision.reason?.trim() : undefined
      if (need.message.filesystemAccess) {
        const action: FilesystemAccessAction | null =
          decision.kind === 'allow-once'
            ? 'once'
            : decision.kind === 'deny'
              ? 'deny'
              : decision.kind === 'always' &&
                  (decision.value === 'session' || decision.value === 'always')
                ? decision.value
                : null
        if (!action || !calls.folder)
          throw new Error('This request has no such answer.')
        await calls.folder(need, action, reason || undefined)
        return
      }
      if (decision.kind === 'always') {
        if (!calls.always) throw new Error('This request has no such answer.')
        await calls.always(need)
        return
      }
      if (
        !calls.resolve ||
        (decision.kind !== 'allow-once' && decision.kind !== 'deny')
      )
        throw new Error('This request has no such answer.')
      await calls.resolve(
        need,
        decision.kind === 'deny' ? 'deny' : 'allow',
        reason || undefined,
      )
    },
    [calls],
  )

  const { answerAsk } = backend
  const answer = useCallback(
    async (need: Need, decision: NeedDecision) => {
      // One answer per request at a time: a second press of the same button, or
      // of another, changes nothing while the first is on its way.
      if (sendingRef.current.has(need.key)) return
      sendingRef.current.add(need.key)
      const action = decisionLabel(decision)
      setStatus(need.key, { action })
      try {
        if (need.kind === 'call') {
          await answerCall(need, decision)
        } else {
          if (!answerAsk) throw new Error('This request has no such answer.')
          const reason =
            decision.kind === 'deny' ? decision.reason?.trim() : undefined
          const asWords = !!reason && denialOf(need, reason).with === 'decision'
          const { sessionId: owner, questionId } = need.entry
          const answered = await answerAsk(
            owner,
            questionId,
            replyFor(
              need.entry,
              reason ? { kind: 'deny', reason } : decision,
              asWords,
            ),
          )
          if (answered) merge(answered)
          else await refresh()
          if (reason && !asWords) sendMessage?.(reason)
        }
        setStatus(need.key, null)
      } catch (error) {
        setStatus(need.key, { action, error: errText(error) })
        // Somebody else may have answered it: the list says so, and the bar
        // goes on to the next.
        if (need.kind === 'ask') void refresh()
      } finally {
        sendingRef.current.delete(need.key)
      }
    },
    [answerAsk, answerCall, merge, refresh, sendMessage, setStatus],
  )

  const entryOf = useCallback(
    (questionId: string) =>
      entries?.find((entry) => entry.questionId === questionId),
    [entries],
  )
  const whoAsks = useCallback(
    (need: Need) =>
      need.kind === 'ask'
        ? (need.entry.permission?.subagent ?? null)
        : need.message.sessionId === sessionId
          ? null
          : (subagentOf(need.message.sessionId) ?? 'Sub-agent'),
    [sessionId, subagentOf],
  )
  const statusOf = useCallback((key: string) => statuses.get(key), [statuses])

  const { retryAskRelay } = backend
  const retryRelay = useMemo(
    () =>
      retryAskRelay
        ? async (entry: AskEntry) => {
            const state = await retryAskRelay(entry.sessionId, entry.questionId)
            await refresh()
            if (state !== 'applied')
              throw new Error('Claude Code did not take the answer.')
          }
        : undefined,
    [retryAskRelay, refresh],
  )

  return useMemo(
    () => ({
      sessionId,
      needs,
      active,
      index,
      select: setSelected,
      whoAsks,
      statusOf,
      canAnswer,
      canSayWhy,
      answer,
      entryOf,
      retryRelay,
    }),
    [
      sessionId,
      needs,
      active,
      index,
      whoAsks,
      statusOf,
      canAnswer,
      canSayWhy,
      answer,
      entryOf,
      retryRelay,
    ],
  )
}

export const NeedsYouContext = createContext<NeedsYou | null>(null)

/** `null` outside a chat (a trace, a story): a card answers for itself there. */
export function useNeedsYouContext(): NeedsYou | null {
  return useContext(NeedsYouContext)
}
