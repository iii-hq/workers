// @vitest-environment jsdom
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { avatarImage, hueOfName, initialsOf } from '../src/render/rich'
import { renderApp } from './render-helpers'

const click = async (r: { settle(): Promise<void> }, el: Element) => {
  act(() => {
    ;(el as HTMLElement).click()
  })
  await r.settle()
}

describe('Markdown', () => {
  it('draws the document and sends a tapped link to the script, never opening it', async () => {
    const r = await renderApp(`
      import { Column, createSignal, defineApp, Markdown, Text } from '@iii-dev/native-ui'
      defineApp({
        pages: {
          root: () => {
            const [last, setLast] = createSignal('none')
            return (
              <Column>
                <Text testTag="out">{last()}</Text>
                <Markdown testTag="md" onLink={(href) => setLast(href)}>
                  {'# Title\\n\\nSome **bold** and [a link](https://a.dev/x) and [js](javascript:alert(1)).\\n\\n<script>alert(1)</script>'}
                </Markdown>
                <Markdown testTag="quiet">{'[no handler](https://b.dev)'}</Markdown>
              </Column>
            )
          },
        },
      })
    `)
    const md = r.byTag('md')
    expect(md.querySelector('h1')?.textContent).toBe('Title')
    expect(md.querySelector('strong')?.textContent).toBe('bold')
    // Raw HTML is text, not an element.
    expect(md.querySelector('script')).toBeNull()
    expect(md.textContent).toContain('<script>alert(1)</script>')

    const links = md.querySelectorAll('a')
    expect(links).toHaveLength(2)
    expect(links[0].getAttribute('href')).toBe('https://a.dev/x')
    await click(r, links[0])
    expect(r.byTag('out').textContent).toBe('https://a.dev/x')

    // An unsafe destination stays off the element but still goes to the script as written.
    expect(links[1].hasAttribute('href')).toBe(false)
    await click(r, links[1])
    expect(r.byTag('out').textContent).toBe('javascript:alert(1)')

    // Without onLink a tap does nothing.
    const quiet = r.byTag('quiet').querySelector('a') as HTMLAnchorElement
    const event = new MouseEvent('click', { bubbles: true, cancelable: true })
    act(() => {
      quiet.dispatchEvent(event)
    })
    await r.settle()
    expect(event.defaultPrevented).toBe(true)
    expect(r.byTag('out').textContent).toBe('javascript:alert(1)')
    r.unmount()
  })

  it('draws the start and a note past maxMarkdownChars', async () => {
    const r = await renderApp(`
      import { defineApp, LIMITS, Markdown } from '@iii-dev/native-ui'
      defineApp({ pages: { root: () => <Markdown testTag="md">{'word '.repeat(LIMITS.maxMarkdownChars / 5 + 10)}</Markdown> } })
    `)
    expect(r.byTag('md').querySelector('.nui-md-note')?.textContent).toBe(
      'Showing the first 200,000 of 200,050 characters',
    )
    r.unmount()
  })
})

describe('CodeView', () => {
  it('numbers lines, marks lines and sends the tapped line', async () => {
    const r = await renderApp(`
      import { CodeView, Column, createSignal, defineApp, Text } from '@iii-dev/native-ui'
      defineApp({
        pages: {
          root: () => {
            const [last, setLast] = createSignal('none')
            return (
              <Column>
                <Text testTag="out">{last()}</Text>
                <CodeView testTag="code" language="ts" lineNumbers startLine={40} highlight={[41, [42, 43]]}
                  onSelect={(line) => setLast('line ' + line)}>
                  {'const a = 1\\nlet b = "x"\\n// c\\nd()\\n'}
                </CodeView>
              </Column>
            )
          },
        },
      })
    `)
    const code = r.byTag('code')
    const lines = code.querySelectorAll('.nui-code-line')
    expect(lines).toHaveLength(4)
    expect([...lines].map((l) => l.querySelector('.nui-code-gutter')?.textContent)).toEqual(['40', '41', '42', '43'])
    expect([...lines].map((l) => l.hasAttribute('data-mark'))).toEqual([false, true, true, true])
    expect(lines[0].querySelector('.nui-c-keyword')?.textContent).toBe('const')
    expect(lines[1].querySelector('.nui-c-string')?.textContent).toBe('"x"')
    expect(lines[2].querySelector('.nui-c-comment')?.textContent).toBe('// c')
    // No HTML is injected: the code's text is the line's text.
    expect(lines[1].querySelector('.nui-code-text')?.textContent).toBe('let b = "x"')
    await click(r, lines[2])
    expect(r.byTag('out').textContent).toBe('line 42')
    r.unmount()
  })

  it('draws a diff and cuts past maxCodeChars', async () => {
    const r = await renderApp(`
      import { CodeView, Column, defineApp, LIMITS } from '@iii-dev/native-ui'
      defineApp({
        pages: {
          root: () => (
            <Column>
              <CodeView testTag="diff" language="diff">{'@@ -1 +1 @@\\n-old\\n+new'}</CodeView>
              <CodeView testTag="long">{('x'.repeat(99) + '\\n').repeat(LIMITS.maxCodeChars / 100 + 5)}</CodeView>
            </Column>
          ),
        },
      })
    `)
    const diff = [...r.byTag('diff').querySelectorAll('.nui-code-line')].map((l) => l.getAttribute('data-diff'))
    expect(diff).toEqual(['hunk', 'del', 'add'])
    const long = r.byTag('long')
    expect(long.querySelector('.nui-code-note')?.textContent).toBe('Showing the first 199,999 of 200,500 characters')
    expect(long.querySelectorAll('.nui-code-line')).toHaveLength(2000)
    r.unmount()
  })
})

describe('Avatar', () => {
  it('picks initials and a colour from the name', () => {
    expect(initialsOf('Ada Lovelace')).toBe('AL')
    expect(initialsOf('  grace  brewster hopper ')).toBe('GH')
    expect(initialsOf('linus')).toBe('L')
    expect(initialsOf('')).toBe('')
    expect(hueOfName('Ada Lovelace')).toBe('purple')
    expect(hueOfName('Grace Hopper')).toBe('teal')
    expect(hueOfName('  ')).toBeNull()
  })

  it('takes only small png, jpeg and webp data URIs', () => {
    expect(avatarImage('data:image/png;base64,iVBORw0KGgo=')).toBe('data:image/png;base64,iVBORw0KGgo=')
    expect(avatarImage('data:image/svg+xml;base64,PHN2Zz4=')).toBeNull()
    expect(avatarImage('https://a.dev/me.png')).toBeNull()
    expect(avatarImage(`data:image/png;base64,${'A'.repeat(800_000)}`)).toBeNull()
  })

  it('draws initials in the hue, an icon, the empty face and a status dot; a press goes to the script', async () => {
    const r = await renderApp(`
      import { Avatar, Column, createSignal, defineApp, Text } from '@iii-dev/native-ui'
      defineApp({
        pages: {
          root: () => {
            const [n, setN] = createSignal(0)
            return (
              <Column>
                <Text testTag="out">{String(n())}</Text>
                <Avatar testTag="ada" name="Ada Lovelace" status="ok" onPress={() => setN(n() + 1)} />
                <Avatar testTag="bot" name="Claude" icon="bot" hue="green" shape="rounded" size={40} />
                <Avatar testTag="empty" />
              </Column>
            )
          },
        },
      })
    `)
    const ada = r.byTag('ada')
    expect(ada.tagName).toBe('BUTTON')
    expect(ada.getAttribute('aria-label')).toBe('Ada Lovelace')
    expect(ada.querySelector('.nui-avatar-initials')?.textContent).toBe('AL')
    const face = ada.querySelector('.nui-avatar-face') as HTMLElement
    expect(face.getAttribute('style')).toContain('var(--nui-hue-purple)')
    expect(ada.querySelector('.nui-avatar-dot')).not.toBeNull()
    await click(r, ada)
    expect(r.byTag('out').textContent).toBe('1')

    const bot = r.byTag('bot')
    expect(bot.getAttribute('role')).toBe('img')
    expect(bot.querySelector('svg')).not.toBeNull()
    expect(bot.querySelector('.nui-avatar-initials')).toBeNull()
    expect((bot.querySelector('.nui-avatar-face') as HTMLElement).style.borderRadius).toBe('10px')

    const empty = r.byTag('empty')
    expect((empty.querySelector('.nui-avatar-face') as HTMLElement).style.background).toContain('--nui-elevated')
    expect(empty.querySelector('svg')).not.toBeNull()
    r.unmount()
  })
})

describe('Timestamp', () => {
  it('formats a fixed moment in env.locale, with the full date as its label', async () => {
    const at = new Date(2025, 2, 14, 15, 4).getTime()
    const r = await renderApp(
      `
      import { Column, defineApp, Timestamp } from '@iii-dev/native-ui'
      defineApp({
        pages: {
          root: () => (
            <Column>
              <Timestamp testTag="date" at={${at}} style="date" tone="muted" role="small" />
              <Timestamp testTag="dt" at={${at}} style="dateTime" />
              <Timestamp testTag="none" />
            </Column>
          ),
        },
      })
    `,
      { env: { locale: 'en-US' } },
    )
    const date = r.byTag('date')
    expect(date.tagName).toBe('TIME')
    expect(date.textContent).toBe('Mar 14, 2025')
    expect(date.className).toContain('nui-t-small')
    expect(date.style.color).toBe('var(--nui-muted)')
    expect(date.getAttribute('title')).toBe('Friday, March 14, 2025 at 3:04 PM')
    expect(r.byTag('dt').textContent).toBe('Mar 14, 2025, 3:04 PM')
    expect(r.container.querySelector('[data-testid="none"]')).toBeNull()
    r.unmount()
  })
})
