import { CATALOG_MODEL_KEY_SEP, type ModelOption } from '@/types/chat'
import { formatModelLabel } from '../../model-picker-presentation'

const BY_NAME: ReadonlyArray<[RegExp, string]> = [
  [/^(gpt|codex|o\d)\b/i, 'openai'],
  [/^(claude|fable|opus|sonnet|haiku)\b/i, 'anthropic'],
  [/^gemini\b/i, 'google'],
  [/^grok\b/i, 'xai'],
]

/**
 * Who made a model of an agent that runs several makers': what its row says,
 * else what its name says. Never its id, which is the agent's own to choose.
 */
export const makerOf = ({
  maker,
  label,
}: Pick<ModelOption, 'maker' | 'label'>): string | null =>
  maker ?? BY_NAME.find(([name]) => name.test(label.trim()))?.[1] ?? null

const BRACKETS = /\(([^)]+)\)\s*$/

/**
 * What an agent's models are called: short, as everywhere, but what stands in
 * brackets stays where the name is no longer the only one without it, and two
 * that are called the same go by their ids.
 */
export function agentModelNames(
  options: ReadonlyArray<Pick<ModelOption, 'id' | 'label'>>,
): string[] {
  const short = options.map(({ label }) => formatModelLabel(label))
  const whole = apart(short, (index) => {
    const inside = options[index]?.label.match(BRACKETS)?.[1]
    return inside
      ? `${short[index]} (${formatModelLabel(inside)})`
      : (short[index] ?? '')
  })
  // Of two providers the rows name those, so there one name is no trouble.
  const parts = options.map(({ id }) => id.split(CATALOG_MODEL_KEY_SEP))
  return apart(
    whole,
    (index) => parts[index]?.at(-1) ?? '',
    (index) => parts[index]?.[0] ?? '',
  )
}

/** The names, with another one for each that isn't the only one in its group. */
function apart(
  names: string[],
  other: (index: number) => string,
  group: (index: number) => string = () => '',
): string[] {
  const keys = names.map((name, index) => JSON.stringify([group(index), name]))
  const count = new Map<string, number>()
  for (const key of keys) count.set(key, (count.get(key) ?? 0) + 1)
  return names.map((name, index) =>
    (count.get(keys[index] ?? '') ?? 0) > 1 ? other(index) : name,
  )
}
