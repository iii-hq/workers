// @vitest-environment jsdom
import { expect, it } from 'vitest'
import demo from '../demo.html?raw'
import index from '../index.html?raw'

// A translated page breaks: see the comment in index.html.
it.each([
  ['index', index],
  ['demo', demo],
])('asks the browser not to translate %s', (_, html) => {
  const page = new DOMParser().parseFromString(html, 'text/html')
  expect(page.documentElement.getAttribute('translate')).toBe('no')
  expect(
    page.head.querySelector('meta[name="google"]')?.getAttribute('content'),
  ).toBe('notranslate')
})
