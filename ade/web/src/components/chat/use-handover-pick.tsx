import { useEffect, useRef, useState } from 'react'
import type { ChatBackend } from '@/lib/backend'
import { confirmMove } from '@/lib/backend/approval-settings'
import type { HarnessRefusal } from '@/lib/backend/harness-refusal'
import {
  conversationHarnessId,
  type HarnessCatalog,
  type HarnessEntry,
  harnessEntry,
  storedSessionHarness,
} from '@/lib/harnesses'
import { getSession } from '@/lib/sessions/api'
import { type EarlierCount, readEarlierPart } from '@/lib/sessions/handover'
import {
  canConfirmMove,
  choiceOf,
  type HandoverChoice,
  type HandoverQuestion,
  PENDING_HANDOVER_KEY,
  type PendingHandover,
  parsePendingHandover,
  pendingHandoverOf,
  type StoredPick,
} from '@/lib/sessions/pending-handover'
import { type Conversation, DEFAULT_SPEED, type Message } from '@/types/chat'
import {
  type HarnessPick,
  moveApprovalNeeded,
  type useHarnessSwitch,
} from './use-harness-switch'

interface Options {
  /** The harness can wait for the next message, and the chat is one a person
   *  can hand over. Without it there is no pick here at all. */
  enabled: boolean
  backend: ChatBackend
  conversation: Conversation
  catalog: HarnessCatalog
  /** A turn runs: what would go along is still growing. */
  working: boolean
  /** The questions a refusal can lead to. */
  questions: Pick<
    ReturnType<typeof useHarnessSwitch>,
    'askAnyway' | 'offerNewChat'
  >
  /** What the harness has stored with the chat. `askedAt` is how new the chat's
   *  metadata was when it was asked: an event since then is newer. */
  onStored: (pick: StoredPick | null, askedAt: number | undefined) => void
  /** The harness that has the chat, read again. */
  onHarness: (harness: string) => void
  /** One line for the transcript, announced as well. */
  onNotice: (text: string) => void
  announce: (text: string) => void
  onOpenPicker: () => void
  /** A question or a refusal comes: the picker makes room. */
  onInterrupted: () => void
  /** What was picked is not stored, and sends that waited for it must not go
   *  to the agent that has the chat instead. */
  onNotStored: () => void
}

/** What the person wants; without a choice the chat stays where it is. */
interface Wanted {
  harness: string
  choice?: HandoverChoice
  question?: HandoverQuestion
  onChecked?: (pick: PendingHandover) => void
}

/** The chat's last message, without lines like "This chat stays with Codex". */
function lastMessageOf(messages: readonly Message[]): string {
  let at = messages.length - 1
  while (messages[at]?.role === 'system') at -= 1
  return messages[at]?.id ?? ''
}

const NOT_SENT = 'Your message was not sent: send it again.'
const IN_COMPOSER = 'Your message is back in the composer.'

/**
 * The agent picked for the chat's next message (`harness::switch` with
 * `when: "next_message"`). The pick is the chat's, in every window the same;
 * this hook only holds one while the call that stores it runs. Of several
 * changes made meanwhile the last one is stored.
 */
export function useHandoverPick(options: Options): {
  /** As stored with the chat. */
  stored: PendingHandover | null
  /** For the picker: what is being stored, else what is. */
  shown: PendingHandover | null
  /** A call runs, or a question it led to is open: nothing is sent meanwhile. */
  busy: boolean
  /** The agent that was picked last while it is so; else null. */
  busyFor: string | null
  /** How much would go along now, when that is known. */
  earlier?: EarlierCount
  pick: (target: HarnessEntry, pick: HarnessPick) => void
  /** Another model, effort, speed or option for the picked agent. */
  change: (change: Partial<HandoverChoice>) => void
  /** The person's yes to the question of the pick. */
  agree: () => Promise<void>
  /** Repeat an open pick once in case it was approved elsewhere. */
  checkBeforeSend: () => Promise<boolean>
  /** The chat stays with its agent. Resolves to whether that is stored. */
  takeBack: () => Promise<boolean>
  /** A send came back because the chat was not handed over. Its message is
   *  already back in the composer; `from` had the chat when it was sent. */
  sendRefused: (refusal: HarnessRefusal, from: string) => Promise<void>
  /** As given: the pick is there to be made at all. */
  enabled: boolean
} {
  const { enabled, conversation, catalog, working } = options
  const sessionId = conversation.id
  const harness = conversationHarnessId(conversation)
  const stored = enabled ? pendingHandoverOf(conversation) : null
  const current = useRef({ ...options, stored })
  current.current = { ...options, stored }

  const [wanted, setWanted] = useState<Wanted | null>(null)
  const [busyFor, setBusyFor] = useState<string | null>(null)
  const busy = busyFor !== null
  const latest = useRef<Wanted | null>(null)
  // A missing worker and a change in permissions are separate decisions.
  // Only pressing Agree asks the gate, never editing the pick.
  const anywayFor = useRef<string | null>(null)
  const question = stored?.question
  useEffect(() => {
    if (anywayFor.current !== stored?.harness) anywayFor.current = null
  }, [stored?.harness])
  const waiting = useRef<Array<(harness: string | null) => void>>([])
  // The person left the chat: nobody is there for a question.
  const left = useRef(false)
  useEffect(() => {
    left.current = false
    return () => {
      left.current = true
    }
  }, [])

  const nameOf = (id: string) => harnessEntry(catalog, id).name
  // How much goes along: the harness counts it with a pick, and is asked again
  // after a reload and when the chat has grown.
  const at = lastMessageOf(conversation.messages)
  const atRef = useRef(at)
  atRef.current = at
  const [count, setCount] = useState<{ at: string; earlier?: EarlierCount }>()
  const unread = stored !== null && !busy && !working && count?.at !== at
  useEffect(() => {
    if (!unread) return
    let over = false
    void readEarlierPart(sessionId)
      .catch(() => undefined)
      .then((part) => {
        if (!over) setCount({ at, earlier: part?.cut })
      })
    return () => {
      over = true
    }
  }, [unread, at, sessionId])

  // Said once when it comes and once when it goes; one that is there when the
  // page first knows is read like the rest of the chat.
  const said = useRef<{ harness?: string; question?: string } | null>(null)
  const pickedName = stored && nameOf(stored.harness)
  useEffect(() => {
    if (!enabled) return
    const known = said.current
    said.current = { harness: stored?.harness, question: question?.id }
    if (!known) return
    const { announce } = current.current
    if (known.harness === stored?.harness) {
      if (question && known.question !== question.id)
        announce(question.sentence)
      return
    }
    const before = known.harness
    if (pickedName)
      announce(
        `Handover pending. ${pickedName} gets this chat with your next message.${question ? ` You have to agree first: ${question.sentence}` : ''}`,
      )
    else if (before === harness) announce(`${nameOf(harness)} has this chat.`)
    else announce(`This chat stays with ${nameOf(harness)}.`)
  })

  const metadataAt = () => current.current.conversation.serverMetadataUpdatedAt

  /** Reads again who has the chat and who gets its next message. */
  const reread = async (): Promise<{
    has: string
    next: string
    raw?: StoredPick
  } | null> => {
    const askedAt = metadataAt()
    const meta = await getSession(sessionId).catch(() => null)
    const { conversation: chat, onHarness, onStored } = current.current
    // An event that came meanwhile is newer than this answer.
    const newer = metadataAt() !== askedAt
    if (!meta && !newer) return null
    const has =
      !newer && meta ? storedSessionHarness(meta) : conversationHarnessId(chat)
    const metadata = newer ? chat.sessionMetadata : meta?.metadata
    const raw = metadata?.[PENDING_HANDOVER_KEY]
    const pick = parsePendingHandover(raw)
    if (!newer) {
      onHarness(has)
      onStored(pick && (raw as StoredPick), askedAt)
    }
    return {
      has,
      next: pick?.harness ?? has,
      ...(pick ? { raw: raw as StoredPick } : {}),
    }
  }

  /** Whether to try again, with the old agent's worker gone. */
  const refused = async (
    { harness: to, choice }: Wanted,
    refusal: HarnessRefusal,
  ): Promise<boolean> => {
    const { questions, onNotice, onInterrupted } = current.current
    onInterrupted()
    // What is stored stands, also behind the question.
    setWanted(null)
    if (choice && !left.current) {
      const target = harnessEntry(catalog, to)
      if (refusal.workerGone && !choice.anyway)
        return questions.askAnyway(target, refusal.message)
      const pick = { model: choice.model, effort: choice.thinkingLevel }
      if (await questions.offerNewChat(target, refusal, pick)) return false
    }
    onNotice(refusal.message)
    // No refusal but a failure on the way: it may have been stored.
    if (!/^(switch|target|unknown)_/.test(refusal.code ?? '')) await reread()
    return false
  }

  /** Stores it, or what was wanted meanwhile. Answers the harness that gets the
   *  next message by it, null when it was not stored. */
  const store = async (next: Wanted): Promise<string | null> => {
    const askedAt = metadataAt()
    const decision = next.question
      ? await confirmMove(sessionId, next.harness, next.question)
      : undefined
    if (next.question) {
      if (left.current) return null
      if (latest.current && latest.current !== next)
        return store(latest.current)
      if (decision === 'refused') {
        current.current.onNotice(
          moveApprovalNeeded(nameOf(harness), nameOf(next.harness)),
        )
        return null
      }
      const { stored: pick } = current.current
      if (
        metadataAt() !== askedAt ||
        pick?.harness !== next.harness ||
        pick.question?.id !== next.question.id ||
        pick.question.sentence !== next.question.sentence
      )
        return null
    }
    const result = await current.current.backend.pickHarness?.(
      sessionId,
      next.harness,
      next.choice,
    )
    if (latest.current && latest.current !== next) return store(latest.current)
    if (!result) return null
    if (result.status === 'picked') {
      // No word of the pick: nobody knows what became of it.
      if (next.choice && !result.pending) return (await reread())?.next ?? null
      const { anyway } = next.choice ?? {}
      const pending = parsePendingHandover(result.pending)
      const asks = pending?.question
      if (next.onChecked && next.choice && !left.current) {
        const checked =
          metadataAt() === askedAt ? pending : current.current.stored
        if (
          checked?.harness === next.harness &&
          JSON.stringify(choiceOf(checked)) ===
            JSON.stringify(choiceOf(next.choice))
        )
          next.onChecked(checked)
      }
      anywayFor.current = anyway ? next.harness : null
      if (asks && !next.onChecked) current.current.onInterrupted()
      else if (decision === 'accepted' && metadataAt() === askedAt)
        current.current.announce(
          `Agreed. ${nameOf(next.harness)} gets this chat with your next message.`,
        )
      current.current.onStored(result.pending, askedAt)
      if (result.earlier)
        setCount({ at: atRef.current, earlier: result.earlier })
      return next.harness
    }
    if (await refused(next, result)) {
      const again: Wanted = {
        harness: next.harness,
        choice: next.choice && { ...next.choice, anyway: true },
      }
      latest.current = again
      setWanted(again)
      return store(again)
    }
    return latest.current && latest.current !== next
      ? store(latest.current)
      : null
  }

  const want = (next: Wanted): Promise<boolean> => {
    const running = latest.current !== null
    latest.current = next
    setWanted(next)
    setBusyFor(next.harness)
    const answered = new Promise<boolean>((resolve) => {
      waiting.current.push((stored) => resolve(stored === next.harness))
    })
    if (!running) {
      void store(next).then((stored) => {
        // First, or what waits goes out the moment sending is possible.
        if (stored !== latest.current?.harness) current.current.onNotStored()
        latest.current = null
        setWanted(null)
        setBusyFor(null)
        for (const resolve of waiting.current.splice(0)) resolve(stored)
      })
    }
    return answered
  }

  const pickOf = (one: Wanted): PendingHandover | null =>
    one.choice
      ? { harness: one.harness, name: nameOf(one.harness), ...one.choice }
      : null

  const change = (next: Partial<HandoverChoice>) => {
    const base = latest.current
      ? pickOf(latest.current)
      : current.current.stored
    if (!base) return
    const choice = choiceOf({ ...base, ...next })
    if (JSON.stringify(choice) === JSON.stringify(choiceOf(base))) return
    void wantAgain(base, choice)
  }

  const wantAgain = (
    pick: PendingHandover,
    choice: HandoverChoice,
    question?: HandoverQuestion,
    onChecked?: (pick: PendingHandover) => void,
  ) =>
    want({
      harness: pick.harness,
      question,
      onChecked,
      choice: {
        ...(pick.anyway || anywayFor.current === pick.harness
          ? { anyway: true }
          : {}),
        ...choice,
      },
    })

  const agree = async (): Promise<void> => {
    const { stored: pick } = current.current
    // Only the question on the button the person pressed can be answered.
    if (
      !pick ||
      !canConfirmMove(pick.question) ||
      pick.question.id !== question?.id ||
      pick.question.sentence !== question.sentence ||
      latest.current
    )
      return
    await wantAgain(pick, choiceOf(pick), pick.question)
  }

  /** A notice the first time for each question; said aloud every time. */
  const told = useRef(new Set<string>())
  const tellMissingYes = (to: string, question: HandoverQuestion) => {
    const { id } = question
    const { onNotice, announce } = current.current
    const text = canConfirmMove(question)
      ? `To send this message to ${nameOf(to)}, press Agree first.`
      : moveApprovalNeeded(nameOf(harness), nameOf(to))
    if (told.current.has(id)) announce(text)
    else onNotice(text)
    told.current.add(id)
  }
  const recheck = async (sending: boolean) => {
    const { stored: pick } = current.current
    if (!pick?.question || latest.current) return false
    let ready = false
    await wantAgain(pick, choiceOf(pick), undefined, (checked) => {
      if (checked.question) {
        if (sending) tellMissingYes(checked.harness, checked.question)
      } else ready = true
    })
    return ready
  }
  const checkOnFocus = useRef(recheck)
  checkOnFocus.current = recheck
  useEffect(() => {
    if (!question) return
    const focus = () => void checkOnFocus.current(false)
    window.addEventListener('focus', focus)
    return () => window.removeEventListener('focus', focus)
  }, [question])

  /** The question of a refusal, on the line with its button. */
  const showQuestion = async (
    pick: PendingHandover,
    question: HandoverQuestion,
  ) => {
    if (pick.question?.id === question.id) return
    const askedAt = metadataAt()
    const now = await reread()
    const raw = now
      ? now.raw
      : current.current.conversation.sessionMetadata?.[PENDING_HANDOVER_KEY]
    const shown = parsePendingHandover(raw)
    // An event that came meanwhile knows better, and so does another pick.
    if (
      metadataAt() === askedAt &&
      shown?.harness === pick.harness &&
      (!shown.question || shown.question.id === pick.question?.id)
    )
      current.current.onStored(
        { ...(raw as StoredPick), needs_yes: question },
        askedAt,
      )
  }

  const sendRefused = async (
    refusal: HarnessRefusal,
    from: string,
  ): Promise<void> => {
    const { questions, onNotice, onOpenPicker, stored: pick } = current.current
    if (refusal.code === 'harness_mismatch') {
      const now = await reread()
      if (now && now.has !== from)
        onNotice(`This chat now runs in ${nameOf(now.has)}. ${NOT_SENT}`)
      else if (refusal.pending)
        onNotice(
          `The next message of this chat goes to ${nameOf(refusal.pending)} now. ${NOT_SENT}`,
        )
      else if (now) {
        // The harness knows of no pick, whatever the chat still says.
        current.current.onStored(null, metadataAt())
        onNotice(`This chat stays with ${nameOf(from)}. ${NOT_SENT}`)
      } else onNotice(`${refusal.message} ${IN_COMPOSER}`)
      return
    }
    if (refusal.question) {
      if (pick) {
        await showQuestion(pick, refusal.question)
        tellMissingYes(pick.harness, refusal.question)
      } else {
        // The pick came from another window before this one saw it.
        const now = await reread()
        if (!parsePendingHandover(now?.raw)?.question)
          onNotice(refusal.question.sentence)
      }
      return
    }
    if (refusal.workerGone && pick) {
      const { harness: to } = pick
      if (left.current) {
        onNotice(refusal.message)
        return
      }
      const askedAt = metadataAt()
      if (
        (await questions.askAnyway(
          harnessEntry(catalog, to),
          refusal.message,
        )) &&
        metadataAt() === askedAt &&
        current.current.stored?.harness === to
      )
        await wantAgain(pick, { ...choiceOf(pick), anyway: true })
      return
    }
    // The Stop came before the chat moved, or after it.
    if (refusal.code === 'send_stopped') {
      await reread()
      onNotice(`${refusal.message} It is back in the composer.`)
      return
    }
    // A failed release has a transcript entry with the reason. Other refusals
    // already say what to do, including what is keeping the old agent busy.
    onNotice(
      refusal.reason === 'release_failed' && !refusal.workerGone
        ? 'Send your message again to retry the handover.'
        : refusal.message,
    )
    if (
      refusal.code === 'unknown_model' ||
      refusal.code === 'unknown_effort' ||
      refusal.code === 'no_model'
    )
      onOpenPicker()
  }

  return {
    enabled,
    stored,
    shown: wanted ? pickOf(wanted) : stored,
    busy,
    busyFor,
    earlier: stored && count?.at === at ? count.earlier : undefined,
    pick: (target, { model, effort }) =>
      void want({
        harness: target.id,
        choice: { model, thinkingLevel: effort, speed: DEFAULT_SPEED },
      }),
    change,
    agree,
    checkBeforeSend: () => recheck(true),
    takeBack: () => want({ harness }),
    sendRefused,
  }
}
