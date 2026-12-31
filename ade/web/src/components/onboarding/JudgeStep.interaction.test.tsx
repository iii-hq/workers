// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { JudgeStep } from './JudgeStep'
import type { MachineSnapshot, OnboardingController } from './use-onboarding'

function controller(snapshot: Partial<MachineSnapshot>): OnboardingController {
  const installed = snapshot.installed ?? new Set<string>()
  return {
    snapshot: {
      tools: [],
      toolsError: null,
      providers: [],
      providersError: null,
      judgeProvider: null,
      judgeKeyless: new Set<string>(),
      detections: null,
      envFile: '.env',
      installed,
      consoleConfig: null,
      deviceProviders: [],
      browser: null,
      browserError: null,
      waitingFor: [],
      ...snapshot,
    },
    scanning: false,
    refresh: async () => undefined,
    activity: [],
    running: null,
    run: async () => true,
    signInNeeded: new Set(),
    skipStep: () => undefined,
    checkChromium: async () => null,
    installChromium: async () => ({ ok: true as const }),
    judgeInstalled: installed.has('judge'),
    chromiumProgress: null,
    rescan: async () => undefined,
  } as unknown as OnboardingController
}

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
})

const button = (label: string) =>
  [...container.querySelectorAll('button')].find(
    (entry) => entry.textContent?.trim() === label,
  )

describe('JudgeStep, ticking a hosted decision model without its key', () => {
  it('says what Apply waits on, keeps Skip, and puts the focus on the primary action', async () => {
    await act(async () =>
      root.render(
        <JudgeStep
          onboarding={controller({})}
          onBack={() => undefined}
          onNext={() => undefined}
        />,
      ),
    )
    // Arriving by keyboard: Enter must move on, never back.
    expect(document.activeElement?.textContent?.trim()).toBe('Skip')
    const jev = container.querySelector<HTMLInputElement>(
      'input[aria-label="Answer with Jev by TypeSafe"]',
    )
    expect(jev?.checked).toBe(false)
    await act(async () => jev?.click())
    expect(container.textContent).toContain('Paste your TypeSafe key to apply')
    expect(button('Set up a decision model')?.disabled).toBe(true)
    expect(button('Skip')?.disabled).toBe(false)
    // Laya as well: it answers, Jev's missing key still holds Apply.
    const laya = container.querySelector<HTMLInputElement>(
      'input[aria-label="Answer with Laya"]',
    )
    await act(async () => laya?.click())
    expect(button('Set up a decision model')?.disabled).toBe(true)
    await act(async () => jev?.click())
    expect(container.textContent).not.toContain('Paste your TypeSafe key')
    expect(button('Set up a decision model')?.disabled).toBe(false)
  })
})
