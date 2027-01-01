import { describe, expect, it } from 'vitest'
import {
  parseContextCategories,
  sharePercent,
  windowParts,
} from './context-window'

const raw = {
  system_prompt: 6_100,
  summary: 0,
  skills: 1_100,
  tools: 4_200,
  hook_guidance: 0,
  overhead: 700,
  messages: { user: 800, assistant: 2_000, function_result: 3_000, custom: 0 },
}

describe('what fills the context window', () => {
  it('reads the harness’s accounting, and nothing from one without it', () => {
    expect(parseContextCategories(raw)).toMatchObject({
      system: 6_100,
      skills: 1_100,
      tools: 4_200,
      results: 3_000,
      overhead: 700,
    })
    expect(parseContextCategories(undefined)).toBeNull()
    expect(parseContextCategories('12')).toBeNull()
  })

  it('lists the parts that hold something, the conversation’s marked', () => {
    const parts = windowParts({
      categories: parseContextCategories(raw) ?? undefined,
    })
    expect(parts.every((part) => part.tokens > 0)).toBe(true)
    expect(parts.filter((part) => part.conversation)).toHaveLength(3)
    expect(parts.reduce((sum, part) => sum + part.tokens, 0)).toBe(17_900)
  })

  it('never rounds something down to nothing', () => {
    expect(sharePercent(700, 200_000)).toBe('<1%')
    expect(sharePercent(6_100, 200_000)).toBe('3%')
  })
})
