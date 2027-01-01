// @vitest-environment jsdom
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { PlacedChipsContext } from '@/components/chat/PlacedChips'
import { markChips } from './attachments/chip-marks'
import { Markdown } from './markdown'
import { directedParts, openingDirection } from './markdown-text-direction'

function draw(markdown: string): HTMLElement {
  const host = document.createElement('div')
  host.innerHTML = renderToStaticMarkup(<Markdown>{markdown}</Markdown>)
  return host
}

function dirOf(host: HTMLElement, selector: string) {
  const found = host.querySelector(selector)
  if (!found) throw new Error(`nothing matches ${selector}`)
  return found.getAttribute('dir')
}

describe('the direction of a message', () => {
  it('turns each block by its own words', () => {
    const host = draw(
      [
        'An English paragraph.',
        'פסקה בעברית.',
        '## عنوان بالعربية',
        '- פריט ראשון\n- פריט שני',
        '> اقتباس قصير',
        '1. First\n2. Second',
      ].join('\n\n'),
    )
    const root = host.firstElementChild as HTMLElement
    expect(
      [...root.children].map((block) => [
        block.tagName,
        block.getAttribute('dir'),
      ]),
    ).toEqual([
      ['P', null],
      ['P', 'rtl'],
      ['H2', 'rtl'],
      ['UL', 'rtl'],
      ['BLOCKQUOTE', 'rtl'],
      ['OL', null],
    ])
  })

  it('puts no direction on a message that runs from the left', () => {
    const host = draw(
      'Run `pnpm test`, see [the docs](https://example.com).\n\n| a | b |\n| - | - |\n| 1 | two |\n\n- one\n- two',
    )
    expect(host.querySelector('[dir]')).toBeNull()
  })

  it('reads a sentence that opens with an English name from the right', () => {
    expect(dirOf(draw('React هي مكتبة لبناء الواجهات'), 'p')).toBe('rtl')
  })

  it('leaves code and mentions out of the count', () => {
    const host = draw(
      'הרץ `pnpm install and then pnpm test again` עם #file(src/some/long path name here.ts)',
    )
    expect(dirOf(host, 'p')).toBe('rtl')
  })

  it('keeps code, paths and links from the left inside a sentence from the right', () => {
    const host = draw(
      'פתח את `./src/a.ts` ואת #file(src/b.ts) ואז [the docs](https://example.com/a/) או [המדריך](https://example.com/b/)',
    )
    expect(dirOf(host, 'code')).toBe('ltr')
    expect(dirOf(host, '[data-file-path]')).toBe('ltr')
    expect(dirOf(host, 'a[href$="/a/"]')).toBe('ltr')
    expect(dirOf(host, 'a[href$="/b/"]')).toBeNull()
  })

  it('keeps a chip from the left where it stands in the sentence', () => {
    const words = 'שים את  ליד התמונה הזאת'
    const host = document.createElement('div')
    host.innerHTML = renderToStaticMarkup(
      <PlacedChipsContext.Provider
        value={{
          chips: [
            {
              id: 'c1',
              name: 'plan (1).pdf',
              size: 5,
              type: 'application/pdf',
            },
          ],
        }}
      >
        <Markdown>{markChips(words, [{ index: 0, offset: 7 }])}</Markdown>
      </PlacedChipsContext.Provider>,
    )
    expect(dirOf(host, 'p')).toBe('rtl')
    const chip = host.querySelector('p > span[dir]')
    expect(chip?.getAttribute('dir')).toBe('ltr')
    expect(chip?.textContent).toContain('plan (1).pdf')
  })

  it('keeps a bare path and an option in order, in such a sentence only', () => {
    const host = draw(
      'פתח את ./src/a.ts **או /etc/hosts** ואז #file(./src/b.ts)\n\nOpen ./src/a.ts with --force.',
    )
    const apart = [...host.querySelectorAll('bdi')]
    expect(apart.map((part) => part.textContent)).toEqual([
      './src/a.ts',
      '/etc/hosts',
    ])
    expect(apart.every((part) => part.dir === 'ltr')).toBe(true)
    expect(host.querySelector('[data-file-path="./src/b.ts"]')).not.toBeNull()
  })

  it('keeps a code block in a list from the left', () => {
    const host = draw('- הרץ את זה:\n\n  ```sh\n  pnpm test\n  ```')
    expect(dirOf(host, 'ul')).toBe('rtl')
    expect(dirOf(host, '[data-code-block]')).toBe('ltr')
  })

  it('turns a cell that runs against its table, not its column', () => {
    const host = draw(
      '| שם | תיאור |\n| - | - |\n| אחד | הסבר קצר |\n| שניים | Runs again. |',
    )
    expect(host.querySelector('table')?.closest('[dir]')).toBe(
      host.firstElementChild?.firstElementChild,
    )
    expect(host.querySelector('table')?.closest('[dir=rtl]')).not.toBeNull()
    const cells = [...host.querySelectorAll('td')]
    expect(cells.map((cell) => cell.getAttribute('dir'))).toEqual([
      null,
      null,
      null,
      null,
    ])
    expect(
      cells.map((cell) => cell.firstElementChild?.getAttribute('dir')),
    ).toEqual([null, null, null, 'ltr'])
  })
})

/** The block's sides, one for each time it changes, word by word to its end. */
function sidesWhileWritten(text: string): string[] {
  const words = text.split(/(?<= )/)
  const drawn = words.map((_, index) =>
    renderToStaticMarkup(
      <Markdown streaming>{words.slice(0, index + 1).join('')}</Markdown>,
    ),
  )
  drawn.push(renderToStaticMarkup(<Markdown>{text}</Markdown>))
  const sides: string[] = []
  for (const html of drawn) {
    const host = document.createElement('div')
    host.innerHTML = html
    const block = host.querySelector('p')
    if (!block) continue
    const side = block.getAttribute('dir') ?? 'ltr'
    if (side !== sides.at(-1)) sides.push(side)
  }
  return sides
}

describe('a message while it is written', () => {
  it.each([
    [
      'keeps its side through English names',
      'התקן React Router עכשיו ואז Tailwind CSS Vite plugin ואחר כך הרץ בדיקות',
      ['rtl'],
    ],
    [
      'does not count code whose backtick is still open',
      'הרץ `pnpm install and then pnpm test it all again` עכשיו',
      ['rtl'],
    ],
    [
      'turns once when it opens in the other language',
      'React Router Tailwind: התקן עכשיו ואז React שוב ואחר כך הרץ את כל הבדיקות של Vite',
      ['ltr', 'rtl'],
    ],
  ])('%s', (_, text, sides) => {
    expect(sidesWhileWritten(text)).toEqual(sides)
  })

  it('waits with a list whose next number still stands alone', () => {
    for (const next of ['', '\n\n2', '\n\n2. עוד פריט']) {
      const list = `1. React הוא ספרייה${next}`
      const host = document.createElement('div')
      host.innerHTML = renderToStaticMarkup(
        <Markdown streaming>{list}</Markdown>,
      )
      expect(dirOf(host, 'ol')).toBeNull()
    }
  })
})

describe('directedParts', () => {
  const apart = (text: string) =>
    directedParts(text)
      .filter((part) => part.leftToRight)
      .map((part) => part.text)

  it.each([
    [
      'פתח את ./src/a.ts ואז ../b.ts, או ~/c.',
      ['./src/a.ts', '../b.ts', '~/c'],
    ],
    ['ערוך (/etc/hosts) וגם ל-/etc/fstab!', ['/etc/hosts', '/etc/fstab']],
    ['הוסף --force או -f', ['--force', '-f']],
    ['פתח src/components/ בבקשה', ['src/components/']],
    ['שאל את @dana על #12 ועל .env', ['@dana', '#12', '.env']],
    ['קרא ל run() ב C++', ['run()', 'C++']],
    ['ערוך את ./src/זר.tsx', ['./src/זר.tsx']],
  ])('keeps marks at their token: %s', (text, tokens) => {
    expect(apart(text)).toEqual(tokens)
  })

  it('leaves words and their punctuation alone', () => {
    const text = 'זה React, לא Vue... כן/לא - ב-Tailwind (CSS) x--y!'
    expect(directedParts(text)).toEqual([{ text, leftToRight: false }])
  })
})

describe('openingDirection', () => {
  it('stays put while a paragraph in two languages is written', () => {
    const text =
      'هذا مثال على فقرة طويلة تحتوي على نص عربي. Arabic text should flow from the right while English words like JavaScript, React, and API should stay in order within the same line. ثم جملة أخيرة.'
    const words = text.split(' ')
    const seen = words.map((_, index) =>
      openingDirection(words.slice(0, index + 1).join(' ')),
    )
    expect(new Set(seen)).toEqual(new Set(['rtl']))
  })

  it('weighs a short text as a whole', () => {
    expect(openingDirection('Done. تم إصلاح المشكلة في الملف')).toBe('rtl')
    expect(openingDirection('translate مرحبا for the login screen')).toBe('ltr')
    expect(openingDirection('123')).toBeUndefined()
  })
})
