import { type ReactNode, useCallback, useRef, useState } from 'react'
import { useConfirm } from '@/components/ui/ConfirmDialog'
import type { ChatBackend } from '@/lib/backend'
import { confirmMove } from '@/lib/backend/approval-settings'
import type { HarnessRefusal } from '@/lib/backend/harness-refusal'
import {
  DEFAULT_HARNESS_ID,
  type HarnessCatalog,
  type HarnessEntry,
  harnessEntry,
  storedSessionHarness,
} from '@/lib/harnesses'
import { getSession } from '@/lib/sessions/api'
import { canConfirmMove } from '@/lib/sessions/pending-handover'
import type { ModelId, ThinkingLevel } from '@/types/chat'

export const moveApprovalNeeded = (from: string, to: string) =>
  `This can't be confirmed here yet. Stay with ${from}, or start a new chat with ${to}.`

const CONFIRM_TEXT =
  'It gets the earlier messages as text. The current agent’s process ends and its memory does not carry over. A command it left running in the background may keep running; this chat stops following it.'

/** The model picked in the other harness; null = whatever it starts on. */
export interface HarnessPick {
  model: ModelId | null
  effort: ThinkingLevel
}

/** For a chat of iii's own agent, which has no process or memory to lose. */
const CONFIRM_TEXT_FROM_III =
  'It gets the earlier messages as text. A profile, instructions, skills or hooks chosen for this chat stay with iii, and what you always allowed in this chat ends.'

interface Options {
  backend: ChatBackend
  sessionId: string
  /** The harness that has the chat. */
  harness: string
  catalog: HarnessCatalog
  /**
   * harness::switch succeeded, here or in another client: ChatView calls
   * setHarness(conversation.id, harness), and applies what was picked with it.
   */
  onSwitched: (harness: string, pick?: HarnessPick) => void
  /** The switch was tried, and the chat stays where it was. */
  onStayed: () => void
  /** One line for the transcript: ChatView appends a warn notice row and announces it. */
  onNotice: (text: string) => void
  /** Opens a new chat in the harness, for a chat that can't go there. */
  onNewChat?: (harness: string, pick?: HarnessPick) => void
}

/** Whether trying again can't help: this chat never goes to that harness. */
const never = ({ code, reason }: HarnessRefusal) =>
  code === 'target_cannot_switch' || reason === 'not_switchable'

/** Confirm, then move the chat to another harness; follow a chat moved elsewhere. */
export function useHarnessSwitch(options: Options): {
  request: (target: HarnessEntry, pick?: HarnessPick) => Promise<void>
  /** A send came back harness_mismatch: re-read the session and say where the chat went. Stable. */
  followMove: (fallback: string) => Promise<void>
  /** Whether to hand the chat over although its old agent's worker is gone. */
  askAnyway: (target: HarnessEntry, message: string) => Promise<boolean>
  /** Offers a new chat for one that can never go there. False: nothing was asked. */
  offerNewChat: (
    target: HarnessEntry,
    refusal: HarnessRefusal,
    pick?: HarnessPick,
  ) => Promise<boolean>
  dialog: ReactNode
  pending: boolean
} {
  const { confirm, dialog } = useConfirm()
  const [pending, setPending] = useState(false)
  const current = useRef(options)
  current.current = options
  const active = useRef(false)

  // The harness's sentence says what is lost, so this one is red.
  const askAnyway = (target: HarnessEntry, message: string) =>
    confirm({
      title: `Hand over to ${target.name} anyway?`,
      description: message,
      confirmLabel: 'Hand over anyway',
      tone: 'danger',
    })

  const offerNewChat = async (
    target: HarnessEntry,
    refusal: HarnessRefusal,
    pick?: HarnessPick,
  ): Promise<boolean> => {
    const { onNewChat } = current.current
    if (!onNewChat || !never(refusal)) return false
    const start = await confirm({
      title: `This chat can’t go on in ${target.name}`,
      description: refusal.message,
      confirmLabel: `New chat in ${target.name}`,
    })
    if (start) onNewChat(target.id, pick)
    return true
  }

  const request = async (
    target: HarnessEntry,
    pick?: HarnessPick,
  ): Promise<void> => {
    const { backend, sessionId, harness, onSwitched, onNotice } =
      current.current
    if (active.current || !backend.switchHarness) return
    active.current = true
    let stayed = false
    try {
      const accepted = await confirm({
        title: `Continue in ${target.name}?`,
        description:
          harness === DEFAULT_HARNESS_ID ? CONFIRM_TEXT_FROM_III : CONFIRM_TEXT,
      })
      if (!accepted) return
      // No idle re-check: the server refuses a running turn with its own sentence.
      setPending(true)
      stayed = true
      let anyway = false
      let result = await backend.switchHarness(sessionId, target.id)
      while (result.status === 'refused') {
        const { question, message } = result
        const lost = result.workerGone && !anyway
        if (!lost && !question) break
        if (question && !canConfirmMove(question)) {
          onNotice(result.question?.sentence ?? message)
          return
        }
        const agreed = lost
          ? await askAnyway(target, message)
          : await confirm({
              title: `Hand over to ${target.name}?`,
              description: question?.sentence ?? message,
              confirmLabel: 'Agree and hand over',
              // For its guard: the second half of a double click is no yes.
              tone: 'danger',
            })
        if (!agreed) return
        if (lost) anyway = true
        else if (
          !question ||
          (await confirmMove(sessionId, target.id, question)) === 'refused'
        ) {
          onNotice(
            moveApprovalNeeded(
              harnessEntry(current.current.catalog, harness).name,
              target.name,
            ),
          )
          return
        }
        if (
          current.current.sessionId !== sessionId ||
          current.current.harness !== harness
        )
          return
        result = anyway
          ? await backend.switchHarness(sessionId, target.id, { anyway })
          : await backend.switchHarness(sessionId, target.id)
      }
      if (result.status === 'switched') {
        stayed = false
        onSwitched(result.to, pick)
        return
      }
      if (await offerNewChat(target, result, pick)) return
      onNotice(result.message)
      // No refusal but a failure on the way: the chat may have moved.
      if (!result.code || !/^(switch|target)_/.test(result.code)) {
        const meta = await getSession(sessionId).catch(() => null)
        if (meta) onSwitched(storedSessionHarness(meta))
      }
    } finally {
      active.current = false
      if (stayed) current.current.onStayed()
      setPending(false)
    }
  }

  const followMove = useCallback(async (fallback: string): Promise<void> => {
    const { sessionId, catalog, onSwitched, onNotice } = current.current
    const meta = await getSession(sessionId).catch(() => null)
    if (meta) {
      const harness = storedSessionHarness(meta)
      onSwitched(harness)
      onNotice(
        `This chat now runs in ${harnessEntry(catalog, harness).name}. Your message was not sent: send it again.`,
      )
    } else {
      onNotice(fallback)
    }
  }, [])

  return { request, followMove, askAnyway, offerNewChat, dialog, pending }
}
