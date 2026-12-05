import { describe, expect, it } from 'vitest'
import { replyRunsLabel } from './reply-harness'

const options = [
  { id: 'anthropic::claude-opus-5-5', label: 'claude opus 5.5' },
  {
    id: 'claude-code::claude-opus-5-5',
    label: 'claude opus 5.5 (subscription)',
  },
  { id: 'openai::gpt-5.6-luna', label: 'gpt 5.6 luna' },
]

describe('the reply footer’s harness and model (chat harnesses D7, D13)', () => {
  const iii = { name: 'iii', modelOptions: options }

  it('reads "<harness> · <model>" with the model by its name in the list', () => {
    expect(
      replyRunsLabel(iii, {
        model: 'claude-opus-5-5',
        provider: 'anthropic',
      }),
    ).toBe('iii · Claude Opus 5.5')
    expect(
      replyRunsLabel(iii, {
        model: 'claude-opus-5-5',
        provider: 'claude-code',
      }),
    ).toBe('iii · Claude Opus 5.5')
    expect(
      replyRunsLabel(iii, { model: 'gpt-5.6-luna', provider: 'openai' }),
    ).toBe('iii · GPT-5.6 Luna')
  })

  it('finds a model the reply names without its provider', () => {
    expect(replyRunsLabel(iii, { model: 'gpt-5.6-luna' })).toBe(
      'iii · GPT-5.6 Luna',
    )
  })

  it('keeps a model the list doesn’t have as its id, and the harness alone without one', () => {
    expect(
      replyRunsLabel(iii, { model: 'qwen3-coder', provider: 'llamacpp' }),
    ).toBe('iii · qwen3-coder')
    expect(replyRunsLabel(iii, {})).toBe('iii')
  })
})
