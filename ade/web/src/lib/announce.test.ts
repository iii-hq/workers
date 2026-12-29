// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { announce } from './announce'

beforeEach(() => {
  vi.useFakeTimers()
})
afterEach(() => {
  vi.useRealTimers()
  document.body.innerHTML = ''
})

const regions = () => [...document.querySelectorAll('[role="status"]')]

it('changes one hidden line, also for the same words', () => {
  announce('Copied')
  vi.runAllTimers()
  expect(regions().map((r) => r.textContent)).toEqual(['Copied'])
  expect(regions()[0].className).toBe('sr-only')
  announce('Copied')
  expect(regions().map((r) => r.textContent)).toEqual([''])
  vi.runAllTimers()
  expect(regions().map((r) => r.textContent)).toEqual(['Copied'])
})

it('speaks inside the dialog that is open, and outside again after it', () => {
  announce('one')
  document.body.insertAdjacentHTML(
    'beforeend',
    '<div role="dialog"><button type="button">Copy</button></div>',
  )
  const dialog = document.querySelector('[role="dialog"]')
  document.querySelector('button')?.focus()
  announce('two')
  vi.runAllTimers()
  expect(regions().map((r) => [r.parentElement, r.textContent])).toEqual([
    [dialog, 'two'],
  ])
  dialog?.remove()
  announce('three')
  vi.runAllTimers()
  expect(regions().map((r) => [r.parentElement, r.textContent])).toEqual([
    [document.body, 'three'],
  ])
})
