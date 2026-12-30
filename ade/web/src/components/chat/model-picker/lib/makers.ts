import type { ModelOption } from '@/types/chat'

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
