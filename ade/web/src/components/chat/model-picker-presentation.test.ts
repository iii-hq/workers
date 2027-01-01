import { describe, expect, it } from 'vitest'
import { formatModelLabel, modelFamily } from './model-picker-presentation'

describe('formatModelLabel', () => {
  it.each([
    ['Claude Fable 5', 'Fable 5'],
    ['Claude Opus 5.5 (1M context)', 'Opus 5.5'],
    ['claude-haiku-4-5', 'Haiku 4.5'],
    ['claude-sonnet-5-6', 'Sonnet 5.6'],
    ['claude-haiku-4-5-20251001', 'Haiku 4.5 20251001'],
    ['claude-3-5-sonnet-20241022', '3.5 Sonnet 20241022'],
    ['claude-sonnet-5-20260915', 'Sonnet 5 20260915'],
    ['gpt-5-2025-08-07', 'GPT-5 2025 08 07'],
    ['gpt-5-4-2026-03-05', 'GPT-5.4 2026 03 05'],
    ['gemini-2.5-pro-exp-03-25', 'Gemini 2.5 Pro Exp 03 25'],
    ['llama-3-70b', 'Llama 3 70b'],
    ['llama3-1-8b-instruct', 'Llama3.1 8b Instruct'],
    ['qwen3-1.7b', 'Qwen3 1.7b'],
    ['qwen3-0.6b', 'Qwen3 0.6b'],
    ['stablelm-2-1_6b', 'Stablelm 2 1_6b'],
    ['qwen-3-30b-a3b', 'Qwen 3 30b A3b'],
    ['command-r-08-2024', 'Command R 08 2024'],
    ['kimi-k2-5', 'Kimi K2.5'],
    ['gpt-5.6-6', 'GPT-5.6 6'],
    ['gpt-6-astra', 'GPT-6 Astra'],
    ['Claude', 'Claude'],
  ])('%s → %s', (label, expected) => {
    expect(formatModelLabel(label)).toBe(expected)
  })
})

describe('modelFamily', () => {
  it('reads the family off the model, not the provider', () => {
    expect(modelFamily('anthropic::claude-fable-5', 'Claude Fable 5')).toBe(
      'claude',
    )
    expect(modelFamily('claude-code::opus', 'Opus')).toBe('claude')
    expect(modelFamily('openai-codex::gpt-6-astra', 'GPT-6 Astra')).toBe('gpt')
    expect(modelFamily('github-copilot::gpt-4.1', 'GPT-4.1')).toBe('gpt')
    expect(modelFamily('claude-code::gpt-5', 'GPT-5')).toBe('gpt')
    expect(modelFamily('google::gemini-3-pro', 'Gemini 3 Pro')).toBeNull()
  })
})
