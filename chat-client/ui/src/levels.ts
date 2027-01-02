/** What a person can be told of a conversation. */

import type { Level } from './api'

const NAMES: Record<Level, string> = {
  all: 'All new messages',
  mentions: 'Mentions',
  nothing: 'Nothing',
}

/** The choices, "default" first: it goes with their preferences. */
export const levels = (usual: Level): { value: string; label: string }[] => [
  { value: 'default', label: `Default (${NAMES[usual]})` },
  ...Object.entries(NAMES).map(([value, label]) => ({ value, label })),
]

/** As the worker takes it. */
export const levelOf = (value: string) => (value === 'default' ? null : value)
