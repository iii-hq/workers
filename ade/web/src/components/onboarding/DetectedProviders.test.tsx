// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { PlanStep, ProviderState, ToolScan } from '@/lib/onboarding/plan'
import { ModelsStep } from './ModelsStep'
import type { MachineSnapshot, OnboardingController } from './use-onboarding'

vi.mock('@/lib/registry-search', () => ({
  readRegistrySearch: async () => 'disabled',
}))
vi.mock('@/lib/workers-registry', () => ({
  fetchRegistryProviders: () => Promise.resolve([]),
}))

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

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
  modelCount: 13,
  ownsAuthentication: true,
})

function controller(
  snapshot: Partial<MachineSnapshot>,
  run: OnboardingController['run'] = async () => true,
): OnboardingController {
  const full: MachineSnapshot = {
    tools: [],
    toolsError: null,
    providers: [],
    providersError: null,
    judgeProvider: null,
    judgeKeyless: new Set<string>(),
    detections: [],
    envFile: '.env',
    installed: new Set(['llm-router']),
    consoleConfig: null,
    browser: null,
    browserError: null,
    waitingFor: [],
    ...snapshot,
  }
  return {
    snapshot: full,
    latest: () => full,
    scanning: false,
    refresh: async () => undefined,
    reread: async () => undefined,
    activity: [],
    running: null,
    run,
    signInNeeded: new Set(),
    skipStep: () => undefined,
    judgeInstalled: false,
    checkChromium: async () => null,
    installChromium: async () => ({ ok: true as const }),
    chromiumProgress: null,
  }
}

let root: Root | null = null
let host: HTMLElement | null = null
afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  host = null
})

async function mount(onboarding: OnboardingController, onNext = vi.fn()) {
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  await act(async () =>
    root?.render(
      <ModelsStep
        onboarding={onboarding}
        onBack={() => undefined}
        onNext={onNext}
      />,
    ),
  )
  await act(async () => {})
  const button = (name: string) =>
    [...(host?.querySelectorAll('button') ?? [])].find(
      (each) => each.textContent?.trim() === name,
    )
  return { view: host as HTMLElement, button, onNext }
}

describe('the Providers step', () => {
  it('shows the full list when nothing is found on this machine', async () => {
    const { view } = await mount(controller({ tools: [] }))
    expect(view.textContent).toContain('Connect a provider')
    expect(view.querySelector('[data-provider]')).toBeNull()
  })

  it('says which providers were found and starts using them at once', async () => {
    const runs: (readonly PlanStep[])[] = []
    const { view, button } = await mount(
      controller(
        { tools: [tool('claude-code', 'provider-claude-code')] },
        async (_group, steps) => {
          runs.push(steps)
          return true
        },
      ),
    )
    expect(view.textContent).toContain('Found Claude Code')
    expect(view.textContent).toContain(
      'Signed in on this machine · uses your Claude Pro or Max plan',
    )
    // Nothing to tick: it connects as the step shows.
    expect(view.querySelector('input[type="checkbox"]')).toBeNull()
    expect(runs.map((steps) => steps.map((step) => step.kind))).toEqual([
      ['add-workers', 'wait-models'],
    ])
    expect(button('Choose other providers')).toBeDefined()
  })

  it('lists one already connected without running anything, and Continue moves on', async () => {
    const run = vi.fn(async () => true)
    const { view, button, onNext } = await mount(
      controller(
        {
          tools: [tool('claude-code', 'provider-claude-code')],
          providers: [serving('claude-code', 'Claude Code')],
          installed: new Set(['llm-router', 'provider-claude-code']),
        },
        run,
      ),
    )
    expect(run).not.toHaveBeenCalled()
    expect(
      view
        .querySelector('[data-provider="claude-code"]')
        ?.getAttribute('data-state'),
    ).toBe('connected')
    const next = button('Continue')
    expect(next?.disabled).toBe(false)
    await act(async () => next?.click())
    expect(onNext).toHaveBeenCalledTimes(1)
  })

  it('opens the full list on Choose other providers', async () => {
    const { view, button } = await mount(
      controller({
        tools: [tool('claude-code', 'provider-claude-code')],
        providers: [serving('claude-code', 'Claude Code')],
      }),
    )
    await act(async () => button('Choose other providers')?.click())
    expect(view.textContent).toContain('Connect a provider')
    expect(view.querySelector('[data-provider]')).toBeNull()
  })
})
