import { optionChanges } from '@/components/chat/agent-options/use-agent-options'
import {
  AGENT_OPTIONS_SUFFIXES,
  parseAgentOptions,
} from '@/lib/backend/acp-options'
import { parseCatalogModelKey } from '@/lib/catalog-model-key'
import { getIiiClient } from '@/lib/iii-client'
import type { Conversation } from '@/types/chat'

/** Nothing starts until it is done, so a silent agent must not hold it long. */
const TIMEOUT = { timeoutMs: 10_000 }

/** As the agent names it. An older worker takes no notice of it. */
const modelOf = ({ model }: Conversation) =>
  model ? { model: parseCatalogModelKey(model)?.id ?? model } : {}

/**
 * What the person set for the agent in `chat`, for others on the same agent,
 * which keeps it by chat: the mode in all of them, the other options where the
 * model is the same. Rejects when it can't be read or set, so that no chat
 * asks less than the person chose.
 */
export async function copyAgentOptions(
  chat: Conversation,
  others: readonly Conversation[],
): Promise<void> {
  const { harness } = chat
  if (!harness || others.length === 0) return
  await optionChanges(chat.id, harness)
  const client = await getIiiClient()
  const view = parseAgentOptions(
    await client.call(
      `${harness}${AGENT_OPTIONS_SUFFIXES.get}`,
      { session_id: chat.id, ...modelOf(chat) },
      TIMEOUT,
    ),
  )
  if (!view) throw new Error('the agent’s options could not be read')
  if (!view.chosen) return
  const modes = view.options.filter(({ permission }) => permission)
  if (view.asks && !modes.some(({ value }) => value !== null))
    throw new Error('the agent’s mode could not be read')
  await Promise.all(
    others.map(async (other) => {
      for (const { id, value, permission } of view.options) {
        const counts = permission ? view.asks : other.model === chat.model
        if (value === null || !counts) continue
        await client.call(
          `${harness}${AGENT_OPTIONS_SUFFIXES.set}`,
          { session_id: other.id, id, value, ...modelOf(other) },
          TIMEOUT,
        )
      }
    }),
  )
}
