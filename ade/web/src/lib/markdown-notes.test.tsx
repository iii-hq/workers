import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it } from 'vitest'
import { Markdown } from './markdown'

const render = (text: string) =>
  renderToStaticMarkup(<Markdown>{text}</Markdown>)

it.each([
  ['NOTE', 'Note'],
  ['TIP', 'Tip'],
  ['important', 'Important'],
  ['WARNING', 'Warning'],
  ['Caution', 'Caution'],
])('draws [!%s] as a note with its name', (marker, label) => {
  const html = render(`> [!${marker}]\n> What it says.`)
  expect(html).toContain('role="note"')
  expect(html).toContain(`${label}</p>`)
  expect(html).toContain('What it says.')
  expect(html).not.toContain('[!')
  expect(html).not.toContain('<blockquote')
})

it.each([
  ['a block after the marker', '> [!TIP]\n>\n> ### Title\n>\n> - one', '<h3'],
  ['bold words first', '> [!NOTE]\n> **Medium risk** here.', '<strong'],
  ['spaces after the marker', '> [!NOTE]  \n> Words.', 'Words.'],
])('keeps %s', (_, text, kept) => {
  const html = render(text)
  expect(html).toContain('role="note"')
  expect(html).toContain(kept)
  expect(html).not.toContain('[!')
})

it.each([
  '> [!NOTE] an aside',
  '> [!NOTE]*aside*',
  '> [!DANGER]\n> Not one of them.',
  '> Words\n> [!NOTE]',
])('leaves %j the quote it is', (text) => {
  const html = render(text)
  expect(html).toContain('<blockquote')
  expect(html).not.toContain('role="note"')
  expect(html).toContain('[!')
})
