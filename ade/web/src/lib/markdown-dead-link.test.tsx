import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it } from 'vitest'
import { markdownTree } from './markdown'

const drawn = (source: string) =>
  renderToStaticMarkup(markdownTree(source, false))

it.each([
  '[Note](obsidian://open?vault=x)',
  '[Note]()',
  '[Note](javascript:alert)',
])('shows %s as text', (source) => {
  expect(drawn(source)).toContain('Note')
  expect(drawn(source)).not.toContain('<a')
})

it.each([
  '[Note](https://example.com)',
  '[Note](#here)',
  '[Note](mailto:a@example.com)',
])('keeps %s a link', (source) => {
  expect(drawn(source)).toContain('<a')
})
