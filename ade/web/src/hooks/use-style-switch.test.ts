// @vitest-environment jsdom
import { afterEach, expect, it } from 'vitest'
import { styleKind } from '@/lib/style/style-kind'
import { OWN_STYLE } from '@/lib/style/styles'
import { swapStyle } from './use-style-switch'

afterEach(() => {
  styleKind.choose(null)
  localStorage.clear()
})

it("goes to iii's own look and back to the style before it", () => {
  // Nothing to come back to yet: the key isn't taken from the page.
  expect(swapStyle()).toBe(false)
  styleKind.choose('ade:calm')
  expect(swapStyle()).toBe(true)
  expect(styleKind.view().wanted).toBe(OWN_STYLE)
  expect(swapStyle()).toBe(true)
  expect(styleKind.view().wanted).toBe('ade:calm')
})
