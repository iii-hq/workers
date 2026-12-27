/**
 * An agent keeps its options itself, chat by chat (`options::get`, `::set`).
 * Its pill and the model picker both show them, so there is one place where
 * they are: what the picker shows of them is read from the agent, a click there
 * is written to it as one in the pill is, and a send names none.
 */
import type { AgentOption } from '@/lib/backend/acp-options'
import type { ModelId, ModelOption } from '@/types/chat'
import { isEffort, isSpeedField } from '../model-picker/lib/iii-models'
import type {
  ProviderOptionDescriptor,
  ProviderOptionSelection,
} from '../model-picker/lib/types'
import type { AgentOptionsHandle } from './use-agent-options'

type Value = string | boolean

/** The model's name for the option, where the agent has one of its own. */
const modelId = ({ id, modelOption }: AgentOption) => modelOption?.id ?? id
const modelValue = ({ value, modelOption }: AgentOption) =>
  modelOption ? (modelOption.value ?? value) : value

const ON = /^(on|true|yes|enabled)$/i
const OFF = /^(off|false|no|disabled)$/i

/** The agent's word for a value of the model's option; null when it has none. */
function agentValue(option: AgentOption, value: Value): Value | null {
  if (option.type === 'boolean')
    return typeof value === 'boolean' ? value : null
  if (typeof value === 'boolean')
    return (
      option.values.find((one) => (value ? ON : OFF).test(one.value))?.value ??
      null
    )
  return option.values.some((one) => one.value === value) ? value : null
}

/** The agent's option behind one of the model's, if a click can be written to it. */
const optionBehind = (
  handle: AgentOptionsHandle | null,
  descriptor: ProviderOptionDescriptor,
) =>
  descriptor.role === 'mode'
    ? undefined
    : handle?.view.options.find(
        (option) =>
          modelId(option) === descriptor.id &&
          (descriptor.type === 'select'
            ? option.type === 'select'
            : agentValue(option, true) !== null &&
              agentValue(option, false) !== null),
      )

/**
 * What the pill shows beside the picker: the agent's mode, and whatever the
 * model's own list does not have. Null when nothing is left to show, to reset
 * or to say.
 */
export function pillOptions(
  handle: AgentOptionsHandle | null,
  model: ModelOption | undefined,
): AgentOptionsHandle | null {
  if (!handle || !model?.optionDescriptors) return handle
  const inPicker = new Set(
    model.optionDescriptors.map((one) => optionBehind(handle, one)),
  )
  const options = handle.view.options.filter((option) => !inPicker.has(option))
  if (options.length === handle.view.options.length) return handle
  return options.length > 0 || handle.view.chosen || handle.error
    ? { ...handle, view: { ...handle.view, options } }
    : null
}

/**
 * The models as the picker shows them in this chat: the current one with the
 * agent's values, and without an option the agent has not told of (yet).
 */
export function withAgentValues(
  models: ModelOption[],
  current: ModelId | null,
  handle: AgentOptionsHandle | null,
): ModelOption[] {
  return models.map((model) => {
    if (model.id !== current || !model.optionDescriptors) return model
    const ownField = isSpeedField(model)
    return {
      ...model,
      optionDescriptors: model.optionDescriptors.flatMap(
        (descriptor): ProviderOptionDescriptor[] => {
          const option = optionBehind(handle, descriptor)
          // Effort and speed are the chat's, and go with a send.
          if (!option)
            return isEffort(descriptor) || ownField(descriptor)
              ? [descriptor]
              : []
          const value = modelValue(option)
          if (descriptor.type === 'boolean')
            return [
              typeof value === 'boolean'
                ? { ...descriptor, currentValue: value }
                : descriptor,
            ]
          return [
            descriptor.options.some(({ id }) => id === value)
              ? { ...descriptor, currentValue: value as string }
              : descriptor,
          ]
        },
      ),
    }
  })
}

/** Writes what was clicked in the picker to the agent. */
export function pickForAgent(
  handle: AgentOptionsHandle,
  picks: ReadonlyArray<ProviderOptionSelection>,
): void {
  for (const { id, value } of picks) {
    const option = handle.view.options.find((one) => modelId(one) === id)
    const own = option && agentValue(option, value)
    if (option && own !== null && own !== undefined)
      handle.pick(option.id, own, value)
  }
}
