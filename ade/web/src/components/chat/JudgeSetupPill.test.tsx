// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it } from 'vitest'
import { onOnboardingWizardRequest } from '@/lib/onboarding/open'
import { JudgeSetupPill } from './JudgeSetupPill'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let cleanup: (() => void) | null = null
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
  const button = container.querySelector('button')
  if (!button) throw new Error('no button')
  return button
}

describe('JudgeSetupPill', () => {
  it('says no judge is installed and opens setup at the Judge step', () => {
    const asked: (string | undefined)[] = []
    const off = onOnboardingWizardRequest((step) => asked.push(step))
    const button = mount()
    expect(button.textContent).toBe('JudgeInstall')
    expect(button.getAttribute('aria-label')).toBe('Install a judge')
    act(() => button.click())
    off()
    expect(asked).toEqual(['judge'])
  })

  it('does nothing while the composer is locked', () => {
    const button = mount(true)
    expect(button.disabled).toBe(true)
  })
})
