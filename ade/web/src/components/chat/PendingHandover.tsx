import { toSelection } from '@/components/chat/system-prompt-selection'
import type { HarnessModels } from '@/hooks/use-harness-models'
import {
  conversationHarnessId,
  type HarnessCatalog,
  harnessEntry,
} from '@/lib/harnesses'
import type {
  EarlierCount,
  HandoverAgent,
  LeftBehind,
} from '@/lib/sessions/handover'
import type { PendingHandover } from '@/lib/sessions/pending-handover'
import type { Conversation, ModelId, ModelOption } from '@/types/chat'
import { DEFAULT_AGENT_ID } from './agent-defaults'
import { PendingHandoffRow } from './HandoffRow'
import { providerLabel } from './model-picker/lib/iii-reasons'
import { formatModelLabel, providerForModel } from './model-picker-presentation'

const agentWith = (
  model: ModelId | null,
  options: readonly ModelOption[],
): HandoverAgent => {
  const label = options.find(({ id }) => id === model)?.label
  return {
    ...(model ? { modelId: model } : {}),
    ...(label ? { model: formatModelLabel(label) } : {}),
  }
}

/** Who serves the picked model, unless the agent's name says it already. */
export function companyBehind(
  agent: string,
  model: ModelId | null,
  { providers }: Pick<HarnessModels, 'providers'>,
): string | undefined {
  const id = providerForModel(model ?? undefined)
  if (!id || !providers.some((one) => one.id === id)) return undefined
  const company = providerLabel(providers, id)
  return agent.toLowerCase().includes(company.toLowerCase())
    ? undefined
    : company
}

/** What was chosen for a chat of iii's and no other agent takes over, as the
 *  harness names it after the move. */
function chosenInIii({
  agentProfile,
  systemPrompt,
  skills,
}: Conversation): Exclude<LeftBehind, 'hooks'>[] {
  const profile = agentProfile && agentProfile.id !== DEFAULT_AGENT_ID
  const instructions =
    !agentProfile && systemPrompt && toSelection(systemPrompt) !== null
  return [
    ...(profile ? (['profile'] as const) : []),
    ...(instructions ? (['instructions'] as const) : []),
    ...(skills?.length ? (['skills'] as const) : []),
  ]
}

/** The line of the chat's pick, from what the page knows of both agents. */
export function PendingHandoverLine({
  conversation,
  pick,
  catalog,
  model,
  options,
  pickedModel,
  pickedModels,
  earlier,
  onAgree,
  onStay,
}: {
  conversation: Conversation
  pick: PendingHandover
  catalog: HarnessCatalog
  /** The chat's own model, and the list that names it. */
  model: ModelId | null
  options: readonly ModelOption[]
  /** The model the new agent will run on. */
  pickedModel: ModelId | null
  pickedModels: HarnessModels
  earlier?: EarlierCount
  /** See `PendingHandoffRowProps`. */
  onAgree?: () => void
  onStay?: () => void
}) {
  const listed = harnessEntry(catalog, pick.harness)
  const known = catalog.harnesses.includes(listed)
  const target = known || !pick.name ? listed : { ...listed, name: pick.name }
  const company = companyBehind(target.name, pickedModel, pickedModels)
  return (
    <PendingHandoffRow
      source={harnessEntry(catalog, conversationHarnessId(conversation))}
      target={target}
      oldAgent={{
        ...agentWith(model, options),
        profile: conversation.agentProfile?.name,
      }}
      newAgent={agentWith(pickedModel, pickedModels.options)}
      company={company}
      earlier={earlier}
      leftBehind={chosenInIii(conversation)}
      permissions={pick.permissions}
      question={pick.question}
      onAgree={onAgree}
      onStay={onStay}
    />
  )
}
