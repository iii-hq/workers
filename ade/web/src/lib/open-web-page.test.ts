// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { openWebPage } from './open-web-page'

afterEach(() => vi.restoreAllMocks())

it('opens web pages in a new tab, and nothing else', () => {
  const open = vi.spyOn(window, 'open').mockReturnValue(null)
  expect(openWebPage('https://github.com/login/device')).toBe(true)
  expect(openWebPage('HTTP://localhost:3000')).toBe(true)
  expect(open).toHaveBeenCalledTimes(2)
  expect(open).toHaveBeenLastCalledWith(
    'HTTP://localhost:3000',
    '_blank',
    'noopener,noreferrer',
  )
  for (const other of ['', 'github.com', 'mailto:a@b.c', 'file:///etc/hosts']) {
    expect(openWebPage(other)).toBe(false)
  }
  expect(open).toHaveBeenCalledTimes(2)
})
