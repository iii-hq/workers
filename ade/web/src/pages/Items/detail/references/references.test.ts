import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it } from 'vitest'
import { markdownTree } from '@/lib/markdown'
import { referencesIn } from './references'

const ITEM = {
  provider: 'github',
  scope: 'acme/shop',
  url: 'https://git.example/acme/shop/pull/3',
}
/** The words and the address of each link. */
const links = (source: string, item = ITEM) =>
  [
    ...renderToStaticMarkup(
      markdownTree(source, false, referencesIn(item)),
    ).matchAll(/<a href="([^"]*)"[^>]*>(.*?)<\/a>/g),
  ].map(([, to, words]) => [words.replace(/<[^>]*>/g, ''), to])

it('makes links of what the service does, within other looks too', () => {
  expect(links('Closes #12, thanks @mira.\n\n- **see acme/web#4**')).toEqual([
    ['#12', 'https://git.example/acme/shop/issues/12'],
    ['@mira', 'https://git.example/mira'],
    ['acme/web#4', 'https://git.example/acme/web/issues/4'],
  ])
})

it('leaves code, links, escaped ones and headings alone', () => {
  const source =
    '`#12` [#13](https://o.example/13) \\#14 and #15\n\n```\n#16\n```\n\n# 17'
  expect(links(source)).toEqual([
    ['#13', 'https://o.example/13'],
    ['#15', 'https://git.example/acme/shop/issues/15'],
  ])
})

it('tells an escaped one from the same one that is meant', () => {
  const to = (number: number) => [
    `#${number}`,
    `https://git.example/acme/shop/issues/${number}`,
  ]
  expect(links('\\#12 is not it, #12 is')).toEqual([to(12)])
  expect(links('It&#39;s &#128512; \\#12, not #12')).toEqual([to(12)])
  expect(links('> one\n> \\#12 and\n> #13')).toEqual([to(13)])
  expect(links('See acme/my\\_repo#4 and acme/web\\#5')).toEqual([
    ['acme/my_repo#4', 'https://git.example/acme/my_repo/issues/4'],
  ])
  // Beside an address the parser cuts the words, and they lose their place.
  expect(links('me@x.example \\#7 #8').slice(1)).toEqual([to(8)])
})

it('goes by the service, and by the place of the item', () => {
  const gitlab = {
    provider: 'gitlab',
    scope: 'team/apps/web',
    url: 'https://lab.example/team/apps/web/-/merge_requests/1',
  }
  expect(links('See !7', gitlab)).toEqual([
    ['!7', 'https://lab.example/team/apps/web/-/merge_requests/7'],
  ])
  const below = {
    provider: 'gitlab',
    scope: 'team/web',
    url: 'https://lab.example/gitlab/team/web/-/issues/1',
  }
  expect(links('#5, apps/ios!2, @mira', below).map(([, to]) => to)).toEqual([
    'https://lab.example/gitlab/team/web/-/issues/5',
    'https://lab.example/gitlab/apps/ios/-/merge_requests/2',
    'https://lab.example/gitlab/mira',
  ])
  expect(links('\\[issue:8] [issue:9]', gitlab)).toEqual([
    ['[issue:9]', 'https://lab.example/team/apps/web/-/issues/9'],
  ])
  // The same words in another place, though the first are kept.
  const other = { ...ITEM, scope: 'acme/web' }
  const kept = (item: typeof ITEM) =>
    renderToStaticMarkup(markdownTree('On #1', true, referencesIn(item)))
  expect(kept(ITEM)).toContain('/acme/shop/issues/1"')
  expect(kept(other)).toContain('/acme/web/issues/1"')
  expect(renderToStaticMarkup(markdownTree('On #1', true))).not.toContain('<a')
  expect(referencesIn({ ...ITEM, provider: 'jira' })).toBeNull()
})
