import { describe, expect, it } from 'vitest'
import {
  iconOfEachTheme,
  resolveSvgColorScheme,
} from './project-icon-color-scheme'

const url = (svg: string) =>
  `data:image/svg+xml;base64,${Buffer.from(svg, 'utf8').toString('base64')}`
const read = (of?: string) =>
  Buffer.from(of?.split(',')[1] ?? '', 'base64').toString('utf8')

const svg = (style: string, more = '') =>
  `<svg${more} xmlns="http://www.w3.org/2000/svg"><style>${style}</style></svg>`

describe('an SVG that knows both themes', () => {
  it('becomes one for each', () => {
    const both = iconOfEachTheme(
      url(svg('.é{fill:#000}@media(prefers-color-scheme:dark){.é{fill:#fff}}')),
    )
    expect(read(both?.light)).toBe(svg('.é{fill:#000}'))
    expect(read(both?.dark)).toBe(svg('.é{fill:#000}.é{fill:#fff}'))
  })

  it('has the dark colour on its root, where the style sets it there', () => {
    const icon = svg(
      ':root{color:#111827}@media(prefers-color-scheme:dark){:root{color:#F8FAFC}}',
    )
    expect(resolveSvgColorScheme(icon, 'dark')).toBe(
      svg(':root{color:#111827}:root{color:#F8FAFC}', ' color="#F8FAFC"'),
    )
  })

  it.each([
    ['a picture', 'data:image/png;base64,iVBORw0KGgo='],
    ['one that knows no theme', url(svg('.a{fill:#000}'))],
    ['one that only mentions it', url(svg('/* prefers-color-scheme */'))],
  ])('%s stays one', (_, icon) => {
    expect(iconOfEachTheme(icon)).toBeNull()
  })
})
