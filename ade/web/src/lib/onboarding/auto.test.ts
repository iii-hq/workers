import { describe, expect, it } from 'vitest'
import type { KeyDetection } from '@/lib/secrets'
import {
  type AutoSetupInputs,
  autoConnectPlan,
  autoJudgePlan,
  canAutoSetup,
  joinTitles,
  readAutoSetup,
} from './auto'
import type { ProviderState, ToolScan } from './plan'

const tool = (
  id: string,
  worker: string,
  state: Partial<ToolScan> = {},
): ToolScan => ({
  id,
  name: id,
  installed: true,
  signed_in: true,
  provider_worker: worker,
  ...state,
})

const CLAUDE = tool('claude-code', 'provider-claude-code')
const CODEX = tool('codex', 'provider-openai-codex')

const serving = (id: string, title: string, modelCount = 5): ProviderState => ({
  id,
  title,
  configured: false,
  available: true,
  modelCount,
  ownsAuthentication: true,
})

const key = (name: string): KeyDetection => ({
  name,
  stored: false,
  sources: [
    {
      kind: 'login_shell',
      location: 'login shell (zsh)',
      hint: 'sk-…9f2c',
      matches_stored: false,
    },
  ],
})

function inputs(overrides: Partial<AutoSetupInputs> = {}): AutoSetupInputs {
  return {
    tools: [],
    providers: [],
    detections: [],
    installed: new Set(['llm-router', 'secrets']),
    judgeProvider: null,
    judgeKeyless: new Set(),
    ...overrides,
  }
}

describe('readAutoSetup', () => {
  it('finds nothing on a machine with no sign-in and no key: the wizard is for that', () => {
    const setup = readAutoSetup(inputs())
    expect(canAutoSetup(setup)).toBe(false)
    expect(setup.connect).toEqual([])
    expect(setup.judge).toBeNull()
  })

  it('connects a signed-in coding agent with nothing typed', () => {
    const machine = inputs({ tools: [CLAUDE] })
    const setup = readAutoSetup(machine)
    expect(canAutoSetup(setup)).toBe(true)
    expect(setup.connect.map(({ choice }) => choice.providerId)).toEqual([
      'claude-code',
    ])
    expect(autoConnectPlan(setup, machine)).toEqual([
      {
        kind: 'add-workers',
        workers: ['provider-claude-code'],
        why: expect.any(Object),
      },
      { kind: 'wait-models', providerId: 'claude-code', title: 'Claude Code' },
    ])
    // Claude alone brings no judge: the composer offers one.
    expect(setup.judge).toBeNull()
  })

  it('says a signed-out coding agent quietly and moves on with the other', () => {
    const setup = readAutoSetup(
      inputs({ tools: [CLAUDE, { ...CODEX, signed_in: false }] }),
    )
    expect(setup.connect.map(({ choice }) => choice.providerId)).toEqual([
      'claude-code',
    ])
    expect(setup.signedOut).toEqual([
      { title: 'Codex', signIn: 'codex login', plan: 'your ChatGPT plan' },
    ])
    // Signed in, but not with what the provider needs: said as the scan says it.
    const apiKey = readAutoSetup(
      inputs({
        tools: [
          CLAUDE,
          {
            ...CODEX,
            signed_in: false,
            sign_in_note:
              'Codex is signed in with an API key, not a ChatGPT account',
          },
        ],
      }),
    )
    expect(apiKey.signedOut[0].note).toBe(
      'Codex is signed in with an API key, not a ChatGPT account',
    )
  })

  it('wires the judge through Codex when Codex is signed in', () => {
    const machine = inputs({ tools: [CLAUDE, CODEX] })
    const setup = readAutoSetup(machine)
    expect(setup.connect.map(({ choice }) => choice.providerId)).toEqual([
      'claude-code',
      'openai-codex',
    ])
    expect(setup.judge).toMatchObject({ option: { id: 'openai' }, via: true })
    // Not before Codex serves models: the judge borrows its sign-in.
    expect(autoJudgePlan(setup, machine)).toEqual([])
    const after = {
      ...machine,
      installed: new Set([
        ...machine.installed,
        'provider-claude-code',
        'provider-openai-codex',
      ]),
      providers: [
        serving('claude-code', 'Claude Code'),
        serving('openai-codex', 'Codex'),
      ],
    }
    expect(autoJudgePlan(setup, after).map((step) => step.kind)).toEqual([
      'add-workers',
      'set-config',
      'set-config',
      'check-judge',
    ])
  })

  it('needs no run at all when a provider already serves models', () => {
    const machine = inputs({
      tools: [CLAUDE],
      providers: [serving('claude-code', 'Claude Code', 14)],
      installed: new Set(['llm-router', 'provider-claude-code']),
    })
    const setup = readAutoSetup(machine)
    expect(canAutoSetup(setup)).toBe(true)
    expect(setup.serving.map((choice) => choice.providerId)).toEqual([
      'claude-code',
    ])
    expect(autoConnectPlan(setup, machine)).toEqual([])
  })

  it('uses a found key only when no subscription gives a model', () => {
    const detections = [key('ANTHROPIC_API_KEY'), key('OPENAI_API_KEY')]
    const alone = readAutoSetup(inputs({ detections }))
    expect(alone.connect).toEqual([
      {
        choice: expect.objectContaining({ providerId: 'anthropic' }),
        key: { mode: 'import', source: 'login_shell' },
      },
    ])
    const withPlan = readAutoSetup(inputs({ tools: [CLAUDE], detections }))
    expect(withPlan.connect.map(({ choice }) => choice.providerId)).toEqual([
      'claude-code',
    ])
  })

  it('leaves a judge that answers alone, and one whose default is unknown', () => {
    const answering = readAutoSetup(
      inputs({
        tools: [CODEX],
        installed: new Set(['llm-router', 'judge', 'judge-laya']),
        judgeProvider: 'laya',
      }),
    )
    expect(answering.judgeAnswering?.id).toBe('laya')
    expect(answering.judge).toBeNull()

    const unknown = readAutoSetup(
      inputs({
        tools: [CODEX],
        installed: new Set(['llm-router', 'judge', 'judge-typesafe']),
        judgeProvider: undefined,
        judgeKeyless: new Set(['typesafe']),
      }),
    )
    expect(unknown.judge).toBeNull()
  })

  it('replaces the keyless Jev the template starts with when Codex can answer', () => {
    const machine = inputs({
      tools: [CODEX],
      providers: [serving('openai-codex', 'Codex')],
      installed: new Set([
        'llm-router',
        'provider-openai-codex',
        'judge',
        'judge-typesafe',
      ]),
      judgeProvider: 'typesafe',
      judgeKeyless: new Set(['typesafe']),
    })
    const setup = readAutoSetup(machine)
    expect(setup.judgeAnswering).toBeNull()
    expect(setup.judge).toMatchObject({ option: { id: 'openai' }, via: true })
    const plan = autoJudgePlan(setup, machine)
    expect(plan[0]).toMatchObject({ workers: ['judge-openai'] })
    expect(plan).toContainEqual(
      expect.objectContaining({ path: ['provider'], value: 'openai' }),
    )
  })

  it('sets up Jev when its key is on the machine and Codex is not', () => {
    const setup = readAutoSetup(
      inputs({ tools: [CLAUDE], detections: [key('TYPESAFE_API_KEY')] }),
    )
    expect(setup.judge).toEqual({
      option: expect.objectContaining({ id: 'typesafe' }),
      key: { mode: 'import', source: 'login_shell' },
    })
  })
})

describe('joinTitles', () => {
  it('reads as a sentence would', () => {
    expect(joinTitles([])).toBe('')
    expect(joinTitles(['Claude Code'])).toBe('Claude Code')
    expect(joinTitles(['Claude Code', 'Codex'])).toBe('Claude Code and Codex')
    expect(joinTitles(['a', 'b', 'c'])).toBe('a, b and c')
  })
})
