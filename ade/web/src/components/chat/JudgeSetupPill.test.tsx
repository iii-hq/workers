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
  /** Holds every step until it resolves: an add still running. */
  gate: null as Promise<void> | null,
}))

vi.mock('@/lib/onboarding/api', () => ({
  readableError: (error: unknown) =>
    error instanceof Error ? error.message : String(error),
  readConsoleConfig: async () => null,
  readProviderStates: async () => harness.providers,
  installedWorkerNames: async () => new Set(harness.installed),
  runStep: async (step: { kind: string; workers?: string[] }) => {
    if (harness.gate) await harness.gate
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
  harness.gate = null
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

  it('keeps focus on the Add that is running, never dropping it to the page', async () => {
    let finish = () => {}
    harness.gate = new Promise<void>((resolve) => {
      finish = resolve
    })
    const trigger = mount()
    await openPopover(trigger)
    const laya = addButton('Laya')
    laya.focus()
    await act(async () => laya.click())
    expect(document.activeElement).toBe(laya)
    expect(laya.disabled).toBe(false)
    expect(laya.getAttribute('aria-disabled')).toBe('true')
    // The others wait; a second click on this one starts nothing.
    expect(addButton('Clef by Cloudflare').disabled).toBe(true)
    await act(async () => laya.click())
    await act(async () => finish())
    await act(async () => {})
    expect(
      harness.steps.filter((step) => step.kind === 'add-workers'),
    ).toHaveLength(1)
  })

  it('asks a hosted decision model for its key first, and adds it with the key', async () => {
    const trigger = mount()
    await openPopover(trigger)
    await act(async () => addButton('Jev by TypeSafe').click())
    await act(async () => {})
    // Nothing is added yet: the key comes first, and the field has focus.
    expect(harness.steps).toEqual([])
    const field = document.activeElement as HTMLInputElement
    expect(field.type).toBe('password')
    expect(field.labels?.[0]?.textContent).toBe('TypeSafe API key')
    expect(addButton('Jev by TypeSafe').getAttribute('aria-expanded')).toBe(
      'true',
    )
    // Add with the field empty only points at it.
    await act(async () => addButton('Jev by TypeSafe').click())
    expect(harness.steps).toEqual([])
    expect(document.activeElement).toBe(field)
    await act(async () => {
      const setValue = Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        'value',
      )?.set
      setValue?.call(field, 'ts-key')
      field.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await act(async () => field.form?.requestSubmit())
    await act(async () => {})
    expect(harness.steps.map((step) => step.kind)).toEqual([
      'add-workers',
      'store-secret',
      'set-config',
      'set-config',
    ])
    expect(harness.steps[1]).toMatchObject({
      name: 'TYPESAFE_API_KEY',
      input: { mode: 'paste', value: 'ts-key' },
    })
  })

  it.each([
    ['the decision model picker that takes its place', false],
    ['the menu that lists that picker at its default', true],
  ])('hands focus to %s', async (_, inMenu) => {
    const container = document.createElement('div')
    container.className = 'composer-shell'
    document.body.append(container)
    const root = createRoot(container)
    const render = (picker: boolean) =>
      act(() =>
        root.render(
          picker ? (
            <>
              <button type="button" data-chat-options-trigger="" />
              <span hidden={inMenu}>
                <div data-iii-ui="judge">
                  <button type="button" aria-haspopup="menu">
                    Decision model
                  </button>
                </div>
              </span>
            </>
          ) : (
            <JudgeSetupPill />
          ),
        ),
      )
    render(false)
    cleanup = () => {
      act(() => root.unmount())
      container.remove()
    }
    const trigger = container.querySelector('button')
    if (!trigger) throw new Error('no trigger')
    await openPopover(trigger)
    const laya = addButton('Laya')
    laya.focus()
    await act(async () => laya.click())
    await act(async () => {})
    // The add landed: the judge's picker replaces the pill.
    render(true)
    await act(
      () => new Promise((resolve) => requestAnimationFrame(() => resolve(0))),
    )
    await act(
      () => new Promise((resolve) => requestAnimationFrame(() => resolve(0))),
    )
    expect(document.activeElement).toBe(
      container.querySelector(
        inMenu ? '[data-chat-options-trigger]' : '[aria-haspopup="menu"]',
      ),
    )
  })

  it('does nothing while the composer is locked', () => {
    const trigger = mount(true)
    expect(trigger.disabled).toBe(true)
  })
})
