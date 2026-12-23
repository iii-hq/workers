import { createContext } from 'react'
import type { HarnessCatalog } from '@/lib/harnesses'
import type { ModelOption } from '@/types/chat'

/**
 * Who ran a conversation's answers (chat harnesses D7, D13): the chat's
 * harness and the model list its replies' models are named from. Provided
 * by ChatView on an engine with the harness catalogue; absent elsewhere, so
 * the switch divider names agents from the built-in list.
 */
export interface ReplyHarness {
  id: string
  name: string
  modelOptions: readonly ModelOption[]
  catalog: HarnessCatalog
}

export const ReplyHarnessContext = createContext<ReplyHarness | null>(null)
