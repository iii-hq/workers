// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { addWorkersWithProgress } from '@/lib/onboarding/api'
import { VoiceSetupFailure, VoiceSetupMic } from './VoiceSetupMic'

vi.mock('@/lib/onboarding/api', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  addWorkersWithProgress: vi.fn(async () => {
    throw new Error('the registry did not answer')
  }),
}))
vi.mock('@/lib/onboarding/functions', () => ({
  awaitFunctions: async () => {},
}))

it('says why voice could not be set up, tries again, and lets go', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  const click = (name: string) =>
    act(async () =>
      [...host.querySelectorAll('button')]
        .find((el) => el.ariaLabel === name || el.textContent === name)
        ?.click(),
    )
  await act(async () =>
    root.render(
      <>
        <VoiceSetupFailure />
        <VoiceSetupMic />
      </>,
    ),
  )
  expect(host.querySelector('[role="alert"]')).toBeNull()
  await click('Dictate')
  expect(host.querySelector('[role="alert"]')?.textContent).toContain(
    'The registry did not answer.',
  )
  await click('Try again')
  expect(addWorkersWithProgress).toHaveBeenCalledTimes(2)
  await click('Not now')
  expect(host.querySelector('[role="alert"]')).toBeNull()
  await act(async () => root.unmount())
  vi.unstubAllGlobals()
})
