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
const show = async (present: boolean, failed = false) => {
  presence.mockReturnValue({ present, loading: false, failed })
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

it('can’t be turned on without the judge worker, and says why', async () => {
  const control = await show(false)
  await act(async () => control.click())
  expect(loadSkillMeaningOn()).toBe(false)
  expect(document.body.textContent).toContain('It can’t be turned on')
})

// Prevents: the row says "off" while it is on, and nobody can turn it off.
it('stays on without the judge worker, and can be turned off', async () => {
  localStorage.setItem('iii-skill-meaning', 'on')
  const control = await show(false)
  expect(control.getAttribute('aria-checked')).toBe('true')
  expect(document.body.textContent).toContain('Nothing is sent now')
  await act(async () => control.click())
  expect(control.getAttribute('aria-checked')).toBe('false')
  expect(loadSkillMeaningOn()).toBe(false)
})

// Prevents: a check that got no answer reads as "nothing is sent".
it('says nothing about the worker when nobody knows', async () => {
  localStorage.setItem('iii-skill-meaning', 'on')
  const control = await show(false, true)
  expect(control.getAttribute('aria-checked')).toBe('true')
  expect(document.body.textContent).not.toContain('isn’t running')
})

// Prevents: the names and descriptions of skills leave the page unsaid.
it('says that the skills go along', async () => {
  await show(true)
  expect(document.body.textContent).toContain(
    'with the names and descriptions of your skills',
  )
})
