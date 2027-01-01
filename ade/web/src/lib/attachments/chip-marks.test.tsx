// @vitest-environment jsdom

import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'

import { PlacedChipsContext } from '@/components/chat/PlacedChips'
import { Markdown } from '@/lib/markdown'
import type { Attachment } from '@/types/chat'
import { markChips } from './chip-marks'

/** `text` drawn with a picture at each offset; the second is `image-2.png`. */
function draw(text: string, ...offsets: number[]): HTMLElement {
  const chips: Attachment[] = offsets.map((offset, index) => ({
    id: String(index),
    name: index ? `image-${index + 1}.png` : 'image.png',
    size: 1,
    type: 'image/png',
    offset,
  }))
  const body = document.createElement('div')
  body.innerHTML = renderToStaticMarkup(
    <PlacedChipsContext.Provider value={{ chips }}>
      <Markdown>
        {markChips(
          text,
          offsets.map((offset, index) => ({ index, offset })),
        )}
      </Markdown>
    </PlacedChipsContext.Provider>,
  )
  return body
}

describe('chips inside a message', () => {
  it('stand where they stood in the draft', () => {
    const body = draw('make  look like , please', 5, 16)
    expect(body.textContent?.trim()).toBe(
      'make image.png look like image-2.png, please',
    )
    expect(body.querySelectorAll('p')).toHaveLength(1)
  })

  it('go at the start and the end, and beside each other', () => {
    expect(draw('hi', 0, 2, 2).textContent?.trim()).toBe(
      'image.png hi image-2.png image-3.png',
    )
  })

  it('leave a heading and a list what they are', () => {
    expect(draw('# Title', 0).querySelector('h1')?.textContent).toBe('Title')
    const list = draw('- one\n- two ', 12)
    expect(list.querySelectorAll('li')).toHaveLength(2)
    expect(list.querySelectorAll('li')[1].textContent?.trim()).toBe(
      'two image.png',
    )
  })

  it('stay in bold, and go in front of code and links', () => {
    expect(draw('**so  it**', 5).querySelector('strong')?.textContent).toBe(
      'so image.png it',
    )
    const code = draw('run `a b` now', 6)
    expect(code.querySelector('code')?.textContent).toBe('a b')
    expect(code.textContent?.trim()).toBe('run image.pnga b now')
  })

  it('leave every kind of line what it is', () => {
    const at = (text: string) => draw(text, text.length)
    const fence = at('```\nerror\n```')
    expect(fence.textContent).not.toContain('`')
    expect(fence.textContent?.trim()).toMatch(/image\.png$/)

    const table = at('| a | b |\n|---|---|\n| c | d |')
    expect(table.querySelectorAll('td')).toHaveLength(2)
    expect(table.querySelectorAll('td')[1].textContent?.trim()).toBe(
      'd image.png',
    )

    const address = at('see https://example.com/page')
    expect(address.querySelector('a')?.getAttribute('href')).toBe(
      'https://example.com/page',
    )
    expect(address.textContent?.trim()).toBe(
      'see https://example.com/page image.png',
    )

    const list = draw('- before\n - after', 0, 9)
    expect(
      [...list.querySelectorAll('li')].map((li) => li.textContent?.trim()),
    ).toEqual(['before', 'after'])
    expect(list.textContent?.replace(/\s+/g, ' ').trim()).toBe(
      'image.png before image-2.png after',
    )

    for (const html of ['<div>x</div>', '<div>x</div>\nand']) {
      const body = at(html)
      expect(body.querySelectorAll('[data-attachment-chip]')).toHaveLength(1)
      expect(body.textContent).not.toMatch(/[\uE000\uE001]/)
    }
  })

  it('keep a list of steps with a picture under each', () => {
    // A chip leaves its space behind: "1. open this⏎⏎[chip] ⏎2. click that".
    const text = '1. open this\n\n \n2. click that\n\n  \n3. done'
    const steps = draw(text, 14, 31, 32)
    expect(
      [...steps.querySelectorAll('ol')].map((ol) => [
        ol.getAttribute('start') ?? '1',
        ol.textContent?.trim(),
      ]),
    ).toEqual([
      ['1', 'open this'],
      ['2', 'click that'],
      ['3', 'done'],
    ])
    expect(steps.textContent?.replace(/\s+/g, ' ').trim()).toBe(
      'open this image.png click that image-2.png image-3.png done',
    )
  })

  it('keep two paragraphs apart, and bold bold', () => {
    const body = draw('Here is the error:\n \nand here the log', 19)
    expect([...body.querySelectorAll('p')].map((p) => p.textContent)).toEqual([
      'Here is the error:',
      'image.png',
      'and here the log',
    ])
    const bold = draw('**Before:** and **After:** differ', 11, 26)
    expect(
      [...bold.querySelectorAll('strong')].map((strong) => strong.textContent),
    ).toEqual(['Before:', 'After:'])
  })

  it('go into the table they stand beside', () => {
    const table = '| a | b |\n|---|---|\n| c | d |\n| e | f |'
    for (const at of [9, 10, 19, 30]) {
      const body = draw(table, at)
      expect(body.querySelectorAll('tr'), `at ${at}`).toHaveLength(3)
      expect(
        body.querySelectorAll('table [data-attachment-chip]'),
        `at ${at}`,
      ).toHaveLength(1)
    }
  })

  it('leave the text as it is without chips', () => {
    expect(markChips('# plain', [])).toBe('# plain')
  })

  it('are only what was attached, never something in the words', () => {
    const own = '\uE0000\uE001&#xE000;0&#57345;'
    const words = `[image.png] \`[image.png]\` ${own} and `
    const body = draw(words, words.length)
    expect(body.querySelectorAll('[data-attachment-chip]')).toHaveLength(1)
    expect(body.textContent?.trim()).toBe(
      '[image.png] [image.png] 00 and image.png',
    )
    // A reply has no chips, and its text stays whole.
    expect(
      renderToStaticMarkup(<Markdown>{'a\uE0000\uE001b'}</Markdown>),
    ).toContain('a\uE0000\uE001b')
  })
})
