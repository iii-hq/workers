// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const harness = vi.hoisted(() => ({
  steps: [] as {
    kind: string
    workers?: string[]
    path?: string[]
    value?: string
  }[],
  installed: new Set<string>(),
  fail: null as Error | null,
  providers: [] as unknown[],
}))

vi.mock('@/lib/onboarding/api', () => ({
  readableError: (error: unknown) =>
    error instanceof Error ? error.message : String(error),
  readConsoleConfig: async () => null,
  readProviderStates: async () => harness.providers,
  installedWorkerNames: async () => new Set(harness.installed),
  runStep: async (step: { kind: string; workers?: string[] }) => {
    if (harness.fail) throw harness.fail
    harness.steps.push(step)
    // The hub brings its dependency in with it.
    if (step.kind === 'add-workers') {
      for (const worker of step.workers ?? []) harness.installed.add(worker)
      if (step.workers?.includes('judge'))
        harness.installed.add('judge-typesafe')
    }
    return {}
  },
}))

const { JudgeSetupPill, resetJudgeSetup } = await import('./JudgeSetupPill')
const { onOnboardingWizardRequest } = await import('@/lib/onboarding/open')

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let cleanup: (() => void) | null = null
beforeEach(() => {
  harness.steps = []
  harness.installed = new Set()
  harness.fail = null
  harness.providers = []
  act(() => resetJudgeSetup())
})
afterEach(() => {
  cleanup?.()
  cleanup = null
})

function mount(disabled = false) {
  const container = document.createElement('div')
  document.body.append(container)
  const root = createRoot(container)
  act(() => root.render(<JudgeSetupPill disabled={disabled} />))
  cleanup = () => {
    act(() => root.unmount())
    container.remove()
  }
  const trigger = container.querySelector('button')
  if (!trigger) throw new Error('no trigger')
  return trigger
}

/** Open the popover; its rows are portalled to the body. */
async function openPopover(trigger: HTMLButtonElement) {
  await act(async () => trigger.click())
  await act(async () => {})
}

function addButton(title: string) {
  const button = [...document.body.querySelectorAll('button')].find(
    (each) =>
      /^(Add|Retry adding) /.test(each.getAttribute('aria-label') ?? '') &&
      each.getAttribute('aria-label')?.endsWith(title),
  )
  if (!button) throw new Error(`no add button for ${title}`)
  return button
}

describe('JudgeSetupPill', () => {
  it('lists the decision models to choose from and installs only the one chosen', async () => {
    const asked: (string | undefined)[] = []
    const off = onOnboardingWizardRequest((step) => asked.push(step))
    const trigger = mount()
    expect(trigger.textContent).toBe('Add a decision model')
    await openPopover(trigger)
    expect(document.body.textContent).toContain('No decision model yet')
    // Opening adds nothing.
    expect(harness.steps).toEqual([])
    await act(async () => addButton('Laya').click())
    await act(async () => {})
    off()
    expect(asked).toEqual([])
    expect(harness.steps.map((step) => step.kind)).toEqual([
      'add-workers',
      'set-config',
    ])
    expect(harness.steps[0].workers).toEqual(['judge', 'judge-laya'])
    expect(harness.steps[1]).toMatchObject({
      path: ['provider'],
      value: 'laya',
    })
  })

  it('leads with Decisions, no key needed, when Codex is signed in', async () => {
    harness.providers = [
      {
        id: 'openai-codex',
        title: 'Codex',
        configured: false,
        available: true,
        modelCount: 3,
        ownsAuthentication: true,
      },
    ]
    const trigger = mount()
    await openPopover(trigger)
    const first = document.body.querySelector(
      '[aria-label="Decision models to add"] li',
    )
    expect(first?.textContent).toContain('Decisions by OpenAI')
    expect(first?.textContent).toContain('No key needed')
    await act(async () => addButton('Decisions by OpenAI').click())
    await act(async () => {})
    expect(harness.steps).toContainEqual(
      expect.objectContaining({ path: ['auth'], value: 'codex' }),
    )
  })

  it('says why an add failed and offers it again', async () => {
    harness.fail = new Error('compose::add is not registered')
    const trigger = mount()
    await openPopover(trigger)
    await act(async () => addButton('Laya').click())
    await act(async () => {})
    expect(document.body.textContent).toContain(
      'compose::add is not registered',
    )
    harness.fail = null
    await act(async () => addButton('Laya').click())
    await act(async () => {})
    expect(harness.steps.length).toBeGreaterThan(0)
  })

  it('does nothing while the composer is locked', () => {
    const trigger = mount(true)
    expect(trigger.disabled).toBe(true)
  })
})
