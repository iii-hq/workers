// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { loadSkillMeaningOn } from '@/lib/skill-meaning-source'
import { SkillMeaningRow } from './SkillMeaningRow'

const presence = vi.hoisted(() => vi.fn())
vi.mock('@/hooks/use-worker-presence', () => ({ useWorkerPresence: presence }))

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  root = createRoot(document.body.appendChild(document.createElement('ul')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})
const show = async (present: boolean) => {
  presence.mockReturnValue({ present, loading: false })
  await act(async () => root.render(<SkillMeaningRow probe />))
  const control = document.querySelector<HTMLElement>('[role="switch"]')
  if (!control) throw new Error('no switch')
  return control
}

it('is off until it is switched on, and says what leaves the page', async () => {
  const control = await show(true)
  expect(control.getAttribute('aria-checked')).toBe('false')
  expect(document.body.textContent).toContain(
    'go to your judge’s provider while you write, before you send',
  )
  await act(async () => control.click())
  expect(control.getAttribute('aria-checked')).toBe('true')
  expect(loadSkillMeaningOn()).toBe(true)
})

it('can’t be on without the judge worker, and says why', async () => {
  localStorage.setItem('iii-skill-meaning', 'on')
  const control = await show(false)
  expect(control.getAttribute('aria-checked')).toBe('false')
  await act(async () => control.click())
  expect(control.getAttribute('aria-checked')).toBe('false')
  expect(document.body.textContent).toContain('the judge worker isn’t running')
  expect((await show(true)).getAttribute('aria-checked')).toBe('true')
})
