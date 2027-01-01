// @vitest-environment jsdom
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { MarqueeLabel } from '@/components/sidebar/MarqueeLabel'
import { TitleText } from './TitleText'

describe('TitleText', () => {
  it('leaves a title that runs from the left as it is', () => {
    const title = 'Fix ./src/a.ts with --force'
    expect(renderToStaticMarkup(<TitleText title={title} />)).toBe(title)
  })

  it('keeps a path and an option in order in one from the right', () => {
    const html = renderToStaticMarkup(
      <TitleText title="תקן את ./src/a.ts עם --force" />,
    )
    expect(html).toBe(
      'תקן את <bdi dir="ltr">./src/a.ts</bdi> עם <bdi dir="ltr">--force</bdi>',
    )
  })

  it('gives the direction to the box that cuts a long title', () => {
    const box = (title: string) => {
      const host = document.createElement('div')
      host.innerHTML = renderToStaticMarkup(
        <MarqueeLabel>{title}</MarqueeLabel>,
      )
      return host.querySelector('.sidebar-marquee')?.getAttribute('dir')
    }
    expect(box('תיקון React Router בסרגל הצד של הקונסולה')).toBe('rtl')
    expect(box('Fix the sidebar')).toBe('ltr')
  })
})
