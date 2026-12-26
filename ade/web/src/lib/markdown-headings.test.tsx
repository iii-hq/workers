import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it } from 'vitest'
import { HeadingAbove, Markdown } from './markdown'

const levels = (html: string) =>
  Array.from(html.matchAll(/<h(\d)(?: aria-level="(\d)")?/g), (m) => [
    m[1],
    m[2],
  ])
const page = <Markdown>{'# One\n\n## Two\n\n#### Four\n\n###### Six'}</Markdown>

it('puts its headings below the one it stands under', () => {
  expect(levels(renderToStaticMarkup(page))).toEqual([
    ['1', undefined],
    ['2', undefined],
    ['4', undefined],
    ['6', undefined],
  ])
  expect(
    levels(
      renderToStaticMarkup(
        <HeadingAbove.Provider value={3}>{page}</HeadingAbove.Provider>,
      ),
    ),
  ).toEqual([
    ['1', '4'],
    ['2', '5'],
    ['4', '6'],
    ['6', '6'],
  ])
})
