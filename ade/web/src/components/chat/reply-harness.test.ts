import { describe, expect, it } from 'vitest'
import { ALL_HARNESS_CAPABILITIES, BUILT_IN_CATALOG } from '@/lib/harnesses'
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
  const iii = {
    id: 'iii',
    name: 'iii',
    modelOptions: options,
    catalog: BUILT_IN_CATALOG,
  }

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

describe('a reply an earlier harness wrote (harness switch)', () => {
  const entry = (id: string, name: string) => ({
    id,
    name,
    description: '',
    worker: 'acp-client',
    state: 'ready' as const,
    capabilities: ALL_HARNESS_CAPABILITIES,
  })
  const claude = {
    id: 'claude-code',
    name: 'Claude Code',
    modelOptions: options,
    catalog: {
      default: 'iii',
      harnesses: [entry('codex', 'Codex'), entry('claude-code', 'Claude Code')],
    },
  }

  it('names that harness and the raw model id', () => {
    expect(
      replyRunsLabel(claude, {
        agent: 'codex',
        provider: 'codex',
        model: 'gpt-5.5',
      }),
    ).toBe('Codex · gpt-5.5')
    expect(
      replyRunsLabel(claude, {
        agent: 'removed-agent',
        provider: 'removed-agent',
        model: 'm-1',
      }),
    ).toBe('removed-agent · m-1')
    // No model reported: acp-client stores the harness id as the model.
    expect(
      replyRunsLabel(claude, {
        agent: 'codex',
        provider: 'codex',
        model: 'codex',
      }),
    ).toBe('Codex')
  })

  it("keeps today's footer for the chat's own harness and a reply naming none", () => {
    expect(
      replyRunsLabel(claude, {
        agent: 'claude-code',
        provider: 'claude-code',
        model: 'claude-opus-5-5',
      }),
    ).toBe('Claude Code · Claude Opus 5.5')
    expect(replyRunsLabel(claude, { model: 'gpt-5.6-luna' })).toBe(
      'Claude Code · GPT-5.6 Luna',
    )
  })
})
