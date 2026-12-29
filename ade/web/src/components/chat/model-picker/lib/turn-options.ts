/**
 * What a turn names of a chat's choices for its model, whether the chat is on
 * screen or starts in the background.
 */
import {
  type AgentProfileSnapshot,
  type Conversation,
  type ModelOption,
  type SpeedLevel,
  THINKING_LOWEST,
  type ThinkingLevel,
} from '@/types/chat'
import {
  chosenOptions,
  effortOn,
  isEffort,
  optionDescriptorsOf,
} from './iii-models'
import { modelOptionsForSend } from './iii-options'

/**
 * The effort a send names: the one the picker shows. A level the model does
 * not list (a profile's, or one it had before) shows as its default, and an
 * agent would fail the turn over it. Rows with the older fields only keep
 * the chat's.
 */
export function turnEffort(
  match: ModelOption | undefined,
  level: ThinkingLevel,
): ThinkingLevel {
  return match?.optionDescriptors && level !== THINKING_LOWEST
    ? effortOn(match.optionDescriptors, level)
    : level
}

export function turnModelOptions(
  match: ModelOption | undefined,
  chat: {
    modelOptions: Conversation['modelOptions']
    thinkingLevel: ThinkingLevel
    speed: SpeedLevel
    agentProfile?: AgentProfileSnapshot
  },
): Conversation['modelOptions'] {
  if (!match || !chat.modelOptions) return undefined
  const offered = optionDescriptorsOf(match)
  const list = modelOptionsForSend(offered, chosenOptions(match, chat))
  // Left out means the model's own, but not where the agent profile names
  // an effort: there the person's Default has to be said.
  return list &&
    chat.agentProfile?.reasoningEffort &&
    offered.some(isEffort) &&
    !list.some(({ id }) => id === 'effort')
    ? [{ id: 'effort', value: 'default' }, ...list]
    : list
}
