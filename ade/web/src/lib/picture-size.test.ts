// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { saveShrinksPictures, shrinksPictures } from './picture-size'

afterEach(() => {
  vi.unstubAllGlobals()
  localStorage.clear()
})

it('shrinks unless it was switched off, also where nothing is kept', () => {
  expect(shrinksPictures()).toBe(true)
  saveShrinksPictures(false)
  expect(shrinksPictures()).toBe(false)
  saveShrinksPictures(true)
  expect(shrinksPictures()).toBe(true)
  vi.stubGlobal('localStorage', {
    getItem() {
      throw new Error('blocked')
    },
    clear() {},
  })
  expect(shrinksPictures()).toBe(true)
})
