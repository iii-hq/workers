import type { SessionUpdate } from '@agentclientprotocol/sdk'
import { cardOf, resultOf } from './cards.ts'

/** Turns what one run of the SDK reports into ACP's updates, in the same order. */
export class Updates {
  private readonly seen = new Set<string>()
  private readonly cwd: string

  constructor(cwd: string) {
    this.cwd = cwd
  }

  read(update: unknown): SessionUpdate | undefined {
    const { type, text, callId, toolCall, content } = Object(update) as Record<string, unknown>
    switch (type) {
      case 'text-delta':
        return this.chunk('agent_message_chunk', text)
      case 'thinking-delta':
        return this.chunk('agent_thought_chunk', text)
      case 'tool-call-started':
        return this.card(callId, { ...cardOf(toolCall, this.cwd), status: 'in_progress' })
      case 'tool-call-completed':
        return this.card(callId, { ...cardOf(toolCall, this.cwd), ...resultOf(toolCall) })
      case 'shell-tool-call-delta': {
        const id = String(callId)
        if (typeof content !== 'string' || !this.seen.has(id)) return undefined
        // Output so far, to be added to what the card already shows.
        const data = content.toWellFormed()
        return {
          sessionUpdate: 'tool_call_update',
          toolCallId: id,
          _meta: { terminal_output: { terminal_id: id, data } },
        }
      }
      // A call whose input still streams, a sub-agent's own steps, counts and
      // whatever comes with a later version: nothing to show.
      default:
        return undefined
    }
  }

  private chunk(
    sessionUpdate: 'agent_message_chunk' | 'agent_thought_chunk',
    text: unknown,
  ): SessionUpdate | undefined {
    if (typeof text !== 'string' || text === '') return undefined
    return { sessionUpdate, content: { type: 'text', text: text.toWellFormed() } }
  }

  private card(callId: unknown, card: ReturnType<typeof cardOf>): SessionUpdate {
    const toolCallId = typeof callId === 'string' && callId ? callId : `call-${this.seen.size + 1}`
    const sessionUpdate = this.seen.has(toolCallId) ? 'tool_call_update' : 'tool_call'
    this.seen.add(toolCallId)
    return { sessionUpdate, toolCallId, ...card } as SessionUpdate
  }
}
