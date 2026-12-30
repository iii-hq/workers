import { type ReactNode, useCallback, useRef, useState } from 'react'
import { useConfirm } from '@/components/ui/ConfirmDialog'
import type { ChatBackend } from '@/lib/backend'
import {
  type HarnessCatalog,
  type HarnessEntry,
  harnessEntry,
} from '@/lib/harnesses'
import { getSession } from '@/lib/sessions/api'
import type { ModelId, ThinkingLevel } from '@/types/chat'

const CONFIRM_TEXT =
  'It gets the earlier messages as text. The current agent’s process ends and its memory does not carry over. A command it left running in the background may keep running; this chat stops following it.'

/** The model picked in the other harness; null = whatever it starts on. */
export interface HarnessPick {
  model: ModelId | null
  effort: ThinkingLevel
}

interface Options {
  backend: ChatBackend
  sessionId: string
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
}

/** Confirm, then move the chat to another harness; follow a chat moved elsewhere. */
export function useHarnessSwitch(options: Options): {
  request: (target: HarnessEntry, pick?: HarnessPick) => Promise<void>
  /** A send came back harness_mismatch: re-read the session and say where the chat went. Stable. */
  followMove: (fallback: string) => Promise<void>
  dialog: ReactNode
  pending: boolean
} {
  const { confirm, dialog } = useConfirm()
  const [pending, setPending] = useState(false)
  const current = useRef(options)
  current.current = options
  const active = useRef(false)

  const request = async (
    target: HarnessEntry,
    pick?: HarnessPick,
  ): Promise<void> => {
    const { backend, sessionId, onSwitched, onNotice } = current.current
    if (active.current || !backend.switchHarness) return
    active.current = true
    let stayed = false
    try {
      const accepted = await confirm({
        title: `Continue in ${target.name}?`,
        description: CONFIRM_TEXT,
      })
      if (!accepted) return
      // No idle re-check: the server refuses a running turn with its own sentence.
      setPending(true)
      stayed = true
      const result = await backend.switchHarness(sessionId, target.id)
      if (result.status === 'switched') {
        stayed = false
        onSwitched(result.to, pick)
      } else onNotice(result.message)
    } finally {
      active.current = false
      if (stayed) current.current.onStayed()
      setPending(false)
    }
  }

  const followMove = useCallback(async (fallback: string): Promise<void> => {
    const { sessionId, catalog, onSwitched, onNotice } = current.current
    const meta = await getSession(sessionId).catch(() => null)
    if (meta?.harness) {
      onSwitched(meta.harness)
      onNotice(
        `This chat now runs in ${harnessEntry(catalog, meta.harness).name}. Your message was not sent: send it again.`,
      )
    } else {
      onNotice(fallback)
    }
  }, [])

  return { request, followMove, dialog, pending }
}
