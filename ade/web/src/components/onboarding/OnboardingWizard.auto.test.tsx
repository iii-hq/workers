// @vitest-environment jsdom

import { act, useSyncExternalStore } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ProviderState, ToolScan } from '@/lib/onboarding/plan'
import type { MachineSnapshot } from './use-onboarding'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

/*
 * A first run reads the machine before it asks anything. With a coding
 * agent signed in, setup runs by itself behind a notice and the wizard
 * never opens; with nothing to connect, the wizard opens as it always did.
 */

const harness = vi.hoisted(() => ({
  saved: [] as { status: string; summary: unknown }[],
  runs: [] as {
    group: string
    steps: readonly unknown[]
    finish: (ok: boolean) => void
  }[],
  kitsStarted: 0,
  listeners: new Set<() => void>(),
  controller: null as unknown,
  kits: [] as unknown[],
  modelsNext: [] as (() => void)[],
  judgeShown: 0,
  switchPhase: 'idle',
  reported: [] as { step: string; properties: Record<string, unknown> }[],
  ctx: { backend: { id: 'real' }, refreshModels: async () => undefined },
}))

vi.mock('@/lib/onboarding/api', () => ({
  fetchOnboardingState: async () => ({ status: 'new', updated_at: 0 }),
  readableError: (error: unknown) => String(error),
  saveOnboardingState: async (status: string, summary: unknown) => {
    harness.saved.push({ status, summary })
  },
}))
vi.mock('@/lib/telemetry', () => ({ setupCompleted: () => undefined }))
vi.mock('@/lib/onboarding/telemetry', () => ({
  finishStep: (choice: { kind: string }) => ({ outcome: choice.kind }),
  reportSetupStep: (
    step: string,
    _number: number,
    properties: Record<string, unknown> = {},
  ) => {
    harness.reported.push({ step, properties })
  },
}))
vi.mock('@/lib/onboarding/tour', () => ({
  prepareTour: async () => undefined,
  openTour: () => undefined,
}))
vi.mock('@/lib/onboarding/kits', () => ({
  onboardingKitsSnapshot: () => harness.kits,
  retryOnboardingKit: async () => undefined,
  startOnboardingKits: async () => {
    harness.kitsStarted += 1
  },
  subscribeOnboardingKits: () => () => undefined,
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtxOptional: () => harness.ctx,
}))
vi.mock('@/lib/engine-switch', async (original) => ({
  ...(await original<typeof import('@/lib/engine-switch')>()),
  useEngineSwitch: () => ({ phase: harness.switchPhase }),
}))
vi.mock('./ModelsStep', () => ({
  ModelsStep: ({ onNext }: { onNext: () => void }) => {
    harness.modelsNext.push(onNext)
    return <footer data-step="models" />
  },
}))
vi.mock('./JudgeStep', () => ({
  JudgeStep: () => {
    harness.judgeShown += 1
    return <footer data-step="judge" />
  },
}))
vi.mock('./use-onboarding', () => {
  const subscribe = (listener: () => void) => {
    harness.listeners.add(listener)
    return () => harness.listeners.delete(listener)
  }
  return {
    SLOW_STEP_MS: 30_000,
    connectedModelCount: async () => 0,
    useOnboarding: () =>
      useSyncExternalStore(subscribe, () => harness.controller),
  }
})

const { OnboardingWizardHost } = await import('./OnboardingWizard')

const tool = (id: string, worker: string, signedIn = true): ToolScan => ({
  id,
  name: id,
  installed: true,
  signed_in: signedIn,
  provider_worker: worker,
})

const serving = (id: string, title: string): ProviderState => ({
  id,
  title,
  configured: false,
  available: true,
  modelCount: 7,
  ownsAuthentication: true,
})

function controller(snapshot: Partial<MachineSnapshot>) {
  return {
    snapshot: {
      tools: [],
      toolsError: null,
      providers: [],
      providersError: null,
      judgeProvider: null,
      judgeKeyless: new Set<string>(),
      detections: [],
      envFile: '.env',
      installed: new Set<string>(['llm-router']),
      consoleConfig: null,
      browser: null,
      browserError: null,
      waitingFor: [],
      ...snapshot,
    },
    latest() {
      return this.snapshot
    },
    scanning: false,
    refresh: async () => undefined,
    activity: [],
    running: null,
    run: (group: string, steps: readonly unknown[]) =>
      new Promise<boolean>((resolve) => {
        harness.runs.push({ group, steps, finish: resolve })
      }),
    signInNeeded: new Set<string>(),
    skipStep: () => undefined,
    checkChromium: async () => null,
    installChromium: async () => ({ ok: true as const }),
    chromiumProgress: null,
  }
}

function settle(next: unknown) {
  harness.controller = next
  for (const listener of harness.listeners) listener()
}

let container: HTMLDivElement
let root: Root

async function mount(snapshot: Partial<MachineSnapshot>) {
  harness.controller = controller(snapshot)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  await act(async () => root.render(<OnboardingWizardHost />))
  // The saved state answers, then the first scan decides.
  await act(async () => {})
}

/** One run ends: the machine is as `after`, and the run reports `ok`. */
async function finishRun(
  index: number,
  after: Partial<MachineSnapshot>,
  ok = true,
) {
  await act(async () => {
    settle(controller(after))
    harness.runs[index].finish(ok)
  })
  await act(async () => {})
}

beforeEach(() => {
  harness.saved = []
  harness.runs = []
  harness.kitsStarted = 0
  harness.modelsNext = []
  harness.judgeShown = 0
  harness.switchPhase = 'idle'
  harness.reported = []
  harness.listeners.clear()
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
})

const notice = () => document.querySelector('section[aria-label="Setup"]')
const wizard = () => document.querySelector('[role="dialog"]')
describe('first run', () => {
  it('always opens on Welcome, even with a coding agent signed in', async () => {
    await mount({ tools: [tool('claude-code', 'provider-claude-code')] })
    expect(wizard()).not.toBeNull()
    expect(wizard()?.textContent).toContain('Welcome to')
    expect(notice()).toBeNull()
    expect(harness.runs).toHaveLength(0)
  })

  it('sets nothing up while the tab may be leaving this engine', async () => {
    const rerender = (phase: string) => {
      harness.switchPhase = phase
      return act(async () => root.render(<OnboardingWizardHost />))
    }
    harness.switchPhase = 'asking'
    await mount({ tools: [] })
    for (const phase of ['checking', 'connected', 'failed']) {
      expect(wizard()).toBeNull()
      await rerender(phase)
    }
    expect(wizard()).toBeNull()
    expect(harness.kitsStarted).toBe(0)
    // The person stays: now it is this engine's turn.
    await rerender('idle')
    expect(wizard()).not.toBeNull()
    expect(harness.kitsStarted).toBe(1)
  })

  it('lists only Welcome and Providers: connecting a provider is the whole of setup', async () => {
    await mount({ tools: [] })
    const steps = [...(wizard()?.querySelectorAll('aside li') ?? [])].map(
      (step) => step.textContent,
    )
    expect(steps.join(' ')).toContain('Welcome')
    expect(steps.join(' ')).toContain('Providers')
    expect(steps.join(' ')).not.toContain('Decision model')
    expect(steps.join(' ')).not.toContain('Explore')
  })

  it('wires the decision model through Codex when Codex is connected in the Models step, with no Decision model step', async () => {
    // Nothing on the machine: the wizard opens, the person signs Codex in there.
    await mount({ tools: [] })
    expect(wizard()).not.toBeNull()
    const start = [...document.querySelectorAll('button')].find((button) =>
      button.textContent?.includes('Get started'),
    )
    await act(async () => start?.click())
    const next = harness.modelsNext.at(-1)
    if (!next) throw new Error('Models did not render')
    const codex = tool('codex', 'provider-openai-codex')
    await act(async () =>
      settle(
        controller({
          tools: [codex],
          providers: [serving('openai-codex', 'Codex')],
          installed: new Set(['llm-router', 'provider-openai-codex']),
        }),
      ),
    )
    await act(async () => next())
    await act(async () => {})
    // Straight to the chat: the wizard is gone and no Judge step showed.
    expect(wizard()).toBeNull()
    expect(harness.judgeShown).toBe(0)
    expect(harness.runs.map((run) => run.group)).toEqual(['judge'])
    expect(harness.runs[0].steps).toContainEqual(
      expect.objectContaining({
        kind: 'set-config',
        configuration: 'judge-openai',
        path: ['auth'],
        value: 'codex',
      }),
    )
    await finishRun(0, {
      tools: [codex],
      providers: [serving('openai-codex', 'Codex')],
      installed: new Set([
        'llm-router',
        'provider-openai-codex',
        'judge',
        'judge-openai',
      ]),
      judgeProvider: 'openai',
    })
    // Wired quietly: the notice says what is connected, never the decision model.
    expect(notice()?.textContent).toContain('Ready to chat')
    expect(notice()?.textContent).not.toMatch(/decision model|judge/i)
    expect(notice()?.textContent).toContain('Add another provider')
    expect(harness.saved.at(-1)).toMatchObject({
      status: 'completed',
      summary: { judge: 'openai' },
    })
  })

  it('lands on the chat after Claude Code connects in the Models step, asking nothing more', async () => {
    await mount({ tools: [] })
    const start = [...document.querySelectorAll('button')].find((button) =>
      button.textContent?.includes('Get started'),
    )
    await act(async () => start?.click())
    const next = harness.modelsNext.at(-1)
    if (!next) throw new Error('Models did not render')
    await act(async () =>
      settle(
        controller({
          tools: [tool('claude-code', 'provider-claude-code')],
          providers: [serving('claude-code', 'Claude Code')],
          installed: new Set(['llm-router', 'provider-claude-code']),
        }),
      ),
    )
    await act(async () => next())
    await act(async () => {})
    expect(wizard()).toBeNull()
    expect(harness.judgeShown).toBe(0)
    expect(harness.runs).toEqual([])
    expect(notice()?.textContent).toContain('Ready to chat')
  })

  it('reports the tour started from the notice as its own step, after setup finished', async () => {
    await mount({ tools: [] })
    const start = [...document.querySelectorAll('button')].find((button) =>
      button.textContent?.includes('Get started'),
    )
    await act(async () => start?.click())
    const next = harness.modelsNext.at(-1)
    if (!next) throw new Error('Models did not render')
    await act(async () =>
      settle(
        controller({
          tools: [tool('claude-code', 'provider-claude-code')],
          providers: [serving('claude-code', 'Claude Code')],
          installed: new Set(['llm-router', 'provider-claude-code']),
        }),
      ),
    )
    await act(async () => next())
    await act(async () => {})
    const take = [...document.querySelectorAll('button')].find((button) =>
      button.textContent?.includes('Take the tour'),
    )
    if (!take) throw new Error('the notice offers no tour')
    harness.reported = []
    await act(async () => take.click())
    await act(async () => {})
    expect(harness.reported.map((entry) => entry.step)).toEqual([
      'tour_started',
      'finish',
    ])
    expect(harness.reported[0].properties).toMatchObject({ entry: 'notice' })
    expect(harness.reported[1].properties).toMatchObject({ outcome: 'tour' })
  })
})
