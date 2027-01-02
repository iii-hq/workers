import { readHarnessModel } from '@/hooks/use-harness-models'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import {
  type ModelId,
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
} from './model-picker/lib/iii-models'
import { modelOptionsForSend } from './model-picker/lib/iii-options'
import type { ProviderOptionSelection } from './model-picker/lib/types'
import { effectiveSpeed, speedOptionsFor } from './speed'

/** The harnesses whose turns take a speed and model options. A turn of any other
 *  takes the effort alone, so nothing else is offered for one that is picked. */
const TAKES_OPTIONS: ReadonlySet<string> = new Set([DEFAULT_HARNESS_ID])

export const takesOptions = (harness: string) => TAKES_OPTIONS.has(harness)

/** The agent a message goes to, and what is chosen for it: the chat's own, or
 *  the one picked for the next message. */
export interface TurnSettings {
  harness: string
  model: ModelId | null
  /** The harness's models. */
  options: ModelOption[]
  thinkingLevel: ThinkingLevel
  speed: SpeedLevel
  /** What was chosen beside effort and speed; absent when nothing was, or when
   *  the agent keeps its options itself. */
  modelOptions?: ProviderOptionSelection[]
  /** The effort the agent profile sets. */
  profileEffort?: string
  /** The list is still being read: a model missing from it may be there. */
  unread: boolean
}

const modelOf = ({ options, model }: TurnSettings) =>
  options.find((option) => option.id === model)

/** The speed a send names: only for a model that has speeds (anything else
 *  keeps the request as it was), and then always, standard included, so that
 *  switching back from Fast takes effect on the next turn. */
export function speedForSend(turn: TurnSettings): SpeedLevel | undefined {
  const match = modelOf(turn)
  return speedOptionsFor(match).length > 0
    ? effectiveSpeed(match, turn.speed)
    : undefined
}

/** The effort a send names: the one the picker shows. A level the model does
 *  not list (a profile's, or one it had before) shows as its default, and an
 *  agent would fail the turn over it. Rows with the older fields only keep
 *  their request. */
export function effortForSend(turn: TurnSettings): ThinkingLevel {
  const descriptors = modelOf(turn)?.optionDescriptors
  return descriptors && turn.thinkingLevel !== THINKING_LOWEST
    ? effortOn(descriptors, turn.thinkingLevel)
    : turn.thinkingLevel
}

/** All options of the model once this chat chose one; see
 *  `ChatStreamOptions.modelOptions`. A model without any gets `[]`, or the
 *  harness would carry the last one's over, and refuse them. A promise only
 *  while the page has not read the model's list yet: what was chosen may not
 *  be left out for that. */
export function optionsForSend(
  turn: TurnSettings,
):
  | ProviderOptionSelection[]
  | undefined
  | Promise<ProviderOptionSelection[] | undefined> {
  const { harness, model, modelOptions, thinkingLevel, speed } = turn
  if (!modelOptions || !model) return undefined
  const of = (match: ModelOption | undefined) => {
    if (!match) return undefined
    const offered = optionDescriptorsOf(match)
    const list = modelOptionsForSend(
      offered,
      chosenOptions(match, { thinkingLevel, speed, modelOptions }),
    )
    // Left out means the model's own, but not where the agent profile names
    // an effort: there the person's Default has to be said.
    return list &&
      turn.profileEffort &&
      offered.some(isEffort) &&
      !list.some(({ id }) => id === 'effort')
      ? [{ id: 'effort', value: 'default' }, ...list]
      : list
  }
  const match = modelOf(turn)
  return match || !turn.unread
    ? of(match)
    : readHarnessModel(harness, model).then(of)
}
