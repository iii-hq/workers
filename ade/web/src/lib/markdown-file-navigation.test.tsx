// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { MessageList } from '@/components/chat/MessageList'
import type { Message } from '@/types/chat'
import { ChatFileNavigation, openChatFile } from './file-navigation'
import { Markdown } from './markdown'
import { resetPanelContextForTests, subscribePanelOpen } from './panel-context'
import { registerExtPage } from './ui-slots'

let container: HTMLDivElement
let root: Root
const opened = vi.fn()
let removePage: () => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  resetPanelContextForTests()
  opened.mockReset()
  removePage = registerExtPage({
    id: 'ide',
    title: 'IDE',
    scope: 'ide',
    path: 'ide/page.js',
    render: () => null,
  })
  subscribePanelOpen(opened)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  removePage()
  resetPanelContextForTests()
  vi.unstubAllGlobals()
})

/** Commit a test tree and flush React updates before inspecting its references. */
async function render(children: ReactNode) {
  await act(() => root.render(children))
}

/** Activate a rendered reference and flush asynchronous navigation or error feedback. */
async function click(selector = 'button') {
  const button = container.querySelector<HTMLButtonElement>(selector)
  expect(button).not.toBeNull()
  await act(async () => {
    button?.click()
  })
}

/** Assert that the last IDE request contains the intended absolute file and coordinates. */
function expectFile(path: string, line?: number, endLine?: number) {
  expect(opened).toHaveBeenLastCalledWith(
    expect.objectContaining({
      pageId: 'ide',
      context: { type: 'file', path, ...(line ? { line, endLine } : {}) },
    }),
  )
}

describe('chat file navigation', () => {
  it('opens the original config_override citation through the real transcript', async () => {
    await render(
      <ChatFileNavigation workingDir="/repo/config-override" enabled>
        <MessageList
          messages={[
            {
              id: 'citation',
              role: 'assistant',
              createdAt: 0,
              content:
                'Referência: [`crates/iii-compose/src/lifecycle.rs:1437–1463`](crates/iii-compose/src/lifecycle.rs#L1437).',
            },
          ]}
        />
      </ChatFileNavigation>,
    )
    const selector =
      'button[title^="open crates/iii-compose/src/lifecycle.rs:"]'
    const button = container.querySelector<HTMLButtonElement>(selector)
    expect(button?.type).toBe('button')
    expect(button?.tabIndex).toBe(0)
    expect(button?.querySelector('code')?.textContent).toContain('1437–1463')
    await click(selector)
    expectFile(
      '/repo/config-override/crates/iii-compose/src/lifecycle.rs',
      1437,
      1437,
    )
    expect(opened).toHaveBeenCalledTimes(1)
    expect(container.querySelector('a[href*="lifecycle.rs"]')).toBeNull()
  })

  it('opens line ranges and decoded absolute paths', async () => {
    await render(
      <ChatFileNavigation workingDir="/unrelated" enabled>
        <Markdown>{'[file](/repo/a%20b.ts#L12-L40)'}</Markdown>
      </ChatFileNavigation>,
    )
    await click()
    expectFile('/repo/a b.ts', 12, 40)
  })

  it('preserves filename:line destinations without allowing unsafe protocols', async () => {
    await render(
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>
          {'[file](README.md:12-40) [unsafe](javascript:alert)'}
        </Markdown>
      </ChatFileNavigation>,
    )
    await click()
    expectFile('/repo/README.md', 12, 40)
    expect(container.querySelector('a')).toBeNull()
    expect(container.textContent).toBe('file unsafe')
    // An element of its own, so its text can be found and has no address.
    const label = container.querySelector('p > span')
    expect(label?.outerHTML).toBe('<span>unsafe</span>')
  })

  it('opens a file named in a link whose address is not supported', async () => {
    await render(
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>{'[`src/a.ts`](vscode://file/repo/src/a.ts)'}</Markdown>
      </ChatFileNavigation>,
    )
    expect(container.querySelector('a')).toBeNull()
    await click()
    expectFile('/repo/src/a.ts')
  })

  it('keeps the directory of each chat and follows directory changes', async () => {
    const chats = (dir: string) => (
      <>
        <ChatFileNavigation workingDir={dir} enabled>
          <Markdown>{'[first](src/a.ts)'}</Markdown>
        </ChatFileNavigation>
        <ChatFileNavigation workingDir="/second" enabled>
          <Markdown>{'[second](src/a.ts)'}</Markdown>
        </ChatFileNavigation>
      </>
    )
    await render(chats('/first'))
    await click()
    expectFile('/first/src/a.ts')
    await act(() =>
      container.querySelectorAll<HTMLButtonElement>('button')[1].click(),
    )
    expectFile('/second/src/a.ts')
    await render(chats('/changed'))
    await click()
    expectFile('/changed/src/a.ts')
  })

  it.each([
    ['src/webhooks/retry.ts:47-51', '/repo/src/webhooks/retry.ts', 47, 51],
    ['notes.md:12', '/repo/notes.md', 12, 12],
    ['/other/a.ts#L3', '/other/a.ts', 3, 3],
  ])('opens inline code %s at its lines', async (text, path, from, to) => {
    await render(
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>{`See \`${text}\`.`}</Markdown>
      </ChatFileNavigation>,
    )
    expect(container.querySelector('button code')?.textContent).toBe(text)
    await click()
    expectFile(path, from, to)
  })

  it.each([
    ['[`src/a.ts:3`](src/a.ts#L3)', 'button', 1],
    ['[`src/a.ts`](src/a.ts)', 'button', 1],
    ['[`src/a.ts:3`](https://example.com/a)', 'a', 0],
    ['[`https://example.com`](https://example.com)', 'a', 0],
  ])('keeps %s one control', async (text, control, buttons) => {
    await render(
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>{text}</Markdown>
      </ChatFileNavigation>,
    )
    expect(container.querySelectorAll('button')).toHaveLength(buttons)
    expect(container.querySelectorAll('a, button')).toHaveLength(1)
    expect(container.querySelector(`${control} code`)).not.toBeNull()
  })

  it('opens #file mentions, but not folders or literal code', async () => {
    await render(
      <ChatFileNavigation workingDir="/repo/" enabled>
        <Markdown>
          {
            '#file(src/a.ts:12-40) #file(src/) `#file(src/b.ts)`\n\n```\n#file(src/c.ts)\n```'
          }
        </Markdown>
      </ChatFileNavigation>,
    )
    // The fenced block's own copy button is not a file opener.
    expect(
      container.querySelectorAll('button:not(.chat-code-block__copy)'),
    ).toHaveLength(1)
    await click()
    expectFile('/repo/src/a.ts', 12, 40)
  })

  it('preserves external links, fragments and routes without nesting interactive mentions', async () => {
    await render(
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>
          {
            '[web](https://example.com/a.ts#L2) [mail](mailto:user@example.com) [route](/workers) [section](#section) [#file(src/a.ts)](https://example.com)'
          }
        </Markdown>
      </ChatFileNavigation>,
    )
    expect(container.querySelectorAll('a')).toHaveLength(5)
    expect(container.querySelectorAll('button')).toHaveLength(0)
    const web = container.querySelector('a')
    expect(web?.getAttribute('href')).toBe('https://example.com/a.ts#L2')
    expect(web?.getAttribute('target')).toBe('_blank')
    expect(web?.getAttribute('rel')).toBe('noopener noreferrer')
    expect(opened).not.toHaveBeenCalled()
  })

  it.each([false, true])(
    'does not invent a workspace when unavailable (enabled=%s)',
    async (enabled) => {
      await render(
        <ChatFileNavigation
          workingDir={enabled ? null : '/repo'}
          enabled={enabled}
        >
          <Markdown>{'[file](src/a.ts) #file(src/a.ts)'}</Markdown>
        </ChatFileNavigation>,
      )
      expect(container.querySelector('a')).toBeNull()
      await click()
      expect(container.querySelector('[role="alert"]')?.textContent).toContain(
        enabled ? 'original folder' : 'disabled',
      )
      expect(opened).not.toHaveBeenCalled()
    },
  )

  it('leaves shared Markdown previews outside a chat unchanged', async () => {
    await render(<Markdown>{'[file](src/a.ts) #file(src/a.ts)'}</Markdown>)
    expect(container.querySelector('button')).toBeNull()
    expect(container.querySelector('a')).not.toBeNull()
  })

  it('shares the opener with the composer and ignores folders or unresolved relative files', () => {
    openChatFile({ path: 'src/a.ts', range: { from: 2, to: 4 } }, '/repo')
    expectFile('/repo/src/a.ts', 2, 4)
    openChatFile({ path: '/repo/b.ts' }, null)
    expectFile('/repo/b.ts')
    expect(() => openChatFile({ path: 'src/' }, '/repo')).toThrow()
    expect(() => openChatFile({ path: 'src/a.ts' }, null)).toThrow()
    expect(opened).toHaveBeenCalledTimes(2)
  })
  it('opens absolute links without a chat folder', async () => {
    await render(
      <ChatFileNavigation workingDir={null} enabled>
        <Markdown>{'[file](/repo/a.ts)'}</Markdown>
      </ChatFileNavigation>,
    )
    await click()
    expectFile('/repo/a.ts')
  })

  it('reports an absent IDE and succeeds after it reconnects', async () => {
    removePage()
    await render(
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>{'[file](a.ts)'}</Markdown>
      </ChatFileNavigation>,
    )
    await click()
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      'IDE is not available',
    )
    expect(opened).not.toHaveBeenCalled()
    removePage = registerExtPage({
      id: 'ide',
      title: 'IDE',
      scope: 'ide',
      path: 'ide/page.js',
      render: () => null,
    })
    await click()
    expectFile('/repo/a.ts')
    expect(container.querySelector('[role="alert"]')).toBeNull()
  })

  it('routes invalid references to an actionable error, never web navigation', async () => {
    await render(
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>{'[bad](src/a.ts#L0)'}</Markdown>
      </ChatFileNavigation>,
    )
    expect(container.querySelector('a')).toBeNull()
    await click()
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(
      'Invalid file reference',
    )
    expect(opened).not.toHaveBeenCalled()
  })

  it('uses historical scope rather than the current chat folder', async () => {
    const messages: Message[] = [
      { id: 'old', role: 'assistant', createdAt: 0, content: '[old](a.ts)' },
      {
        id: 'scope',
        role: 'system',
        kind: 'working-dir',
        createdAt: 1,
        content: '',
        scope: { path: '/new', previousPath: '/old', cause: 'selected' },
      },
      { id: 'new', role: 'assistant', createdAt: 2, content: '[new](a.ts)' },
    ]
    await render(
      <ChatFileNavigation workingDir="/unrelated" enabled messages={messages}>
        <MessageList messages={messages} />
      </ChatFileNavigation>,
    )
    await click('button[title^="open a.ts"]')
    expectFile('/old/a.ts')
    await act(() =>
      container
        .querySelectorAll<HTMLButtonElement>('button[title^="open a.ts"]')[1]
        .click(),
    )
    expectFile('/new/a.ts')
  })

  it('opens an unchanged conversation directly once its history is complete', async () => {
    const messages: Message[] = [
      {
        id: 'initial',
        role: 'assistant',
        createdAt: 0,
        content: '[file](a.ts)',
      },
    ]
    await render(
      <ChatFileNavigation
        workingDir="/repo"
        enabled
        messages={messages}
        historyComplete
      >
        <MessageList messages={messages} />
      </ChatFileNavigation>,
    )
    await click('button[title^="open a.ts"]')
    expectFile('/repo/a.ts')
    expect(document.querySelector('[role="alertdialog"]')).toBeNull()
  })

  it.each([false, true])(
    'keeps confirmation for compacted history (complete=%s)',
    async (historyComplete) => {
      const messages: Message[] = [
        {
          id: 'compact',
          role: 'system',
          kind: 'compaction',
          content: 'summary',
          createdAt: 0,
        },
        {
          id: 'unknown',
          role: 'assistant',
          createdAt: 1,
          content: '[file](a.ts)',
        },
      ]
      await render(
        <ChatFileNavigation
          workingDir="/repo"
          enabled
          messages={messages}
          historyComplete={historyComplete}
        >
          <MessageList messages={messages} />
        </ChatFileNavigation>,
      )
      await click('button[title^="open a.ts"]')
      expect(opened).not.toHaveBeenCalled()
      expect(document.querySelector('[role="alertdialog"]')).not.toBeNull()
    },
  )

  it('asks before resolving legacy messages and allows cancelling', async () => {
    const messages: Message[] = [
      {
        id: 'legacy',
        role: 'assistant',
        createdAt: 0,
        content: '[file](a.ts)',
      },
    ]
    await render(
      <ChatFileNavigation workingDir="/repo" enabled messages={messages}>
        <MessageList messages={messages} />
      </ChatFileNavigation>,
    )
    await click('button[title^="open a.ts"]')
    expect(opened).not.toHaveBeenCalled()
    expect(
      document.querySelector('[role="alertdialog"]')?.textContent,
    ).toContain('/repo/a.ts')
    const buttons = () =>
      Array.from(
        document.querySelectorAll<HTMLButtonElement>(
          '[role="alertdialog"] button',
        ),
      )
    await act(() =>
      buttons()
        .find((b) => b.textContent === 'Cancel')
        ?.click(),
    )
    expect(opened).not.toHaveBeenCalled()
    await click('button[title^="open a.ts"]')
    await act(() =>
      buttons()
        .find((b) => b.textContent === 'Open file')
        ?.click(),
    )
    expectFile('/repo/a.ts')
  })
  it('does not apply an old confirmation after a newer absolute link', async () => {
    const messages: Message[] = [
      {
        id: 'legacy',
        role: 'assistant',
        createdAt: 0,
        content: '[old](a.ts) [new](/new/b.ts)',
      },
    ]
    await render(
      <ChatFileNavigation workingDir="/repo" enabled messages={messages}>
        <MessageList messages={messages} />
      </ChatFileNavigation>,
    )
    await click('button[title^="open a.ts"]')
    await click('button[title^="open /new/b.ts"]')
    const accept = Array.from(
      document.querySelectorAll<HTMLButtonElement>(
        '[role="alertdialog"] button',
      ),
    ).find((b) => b.textContent === 'Open file')
    await act(async () => {
      accept?.click()
    })
    expectFile('/new/b.ts')
    expect(opened).toHaveBeenCalledTimes(1)
  })

  it('opens a whole path with a line from running text', async () => {
    const file = '/home/ada/work/greet.txt'
    await render(
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>{`- The greeting has no name — ${file}:1-1\n  It says only "hi".`}</Markdown>
      </ChatFileNavigation>,
    )
    const button = container.querySelector('button')
    expect(button?.textContent).toBe('greet.txt:1')
    expect(button?.title).toContain(`${file}:1-1 `)
    expect(container.textContent).toContain(
      'The greeting has no name — greet.txt:1',
    )
    await click()
    expectFile(file, 1, 1)
  })
  it('leaves such a path as written where no chat can open it, and in code', async () => {
    const text = 'See /repo/src/a.ts:12-15 there.'
    await render(<Markdown>{text}</Markdown>)
    expect(container.textContent).toBe(text)
    expect(container.querySelector('a, button')).toBeNull()
    const chat = (enabled: boolean) => (
      <ChatFileNavigation workingDir="/repo" enabled={enabled}>
        <Markdown>{text}</Markdown>
      </ChatFileNavigation>
    )
    await render(chat(false))
    expect(container.textContent).toBe(text)
    expect(container.querySelector('a, button')).toBeNull()
    await render(chat(true))
    expect(container.textContent).toBe('See a.ts:12-15 there.')
    await render(
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>{'```\nat /repo/src/a.ts:12\n```'}</Markdown>
      </ChatFileNavigation>,
    )
    expect(container.querySelector('pre')?.textContent).toContain(
      '/repo/src/a.ts:12',
    )
    expect(container.querySelector('[title^="open /repo"]')).toBeNull()
  })
  it('links no path that Markdown cut in two', async () => {
    const links = async (text: string, streaming = false) => {
      await render(
        <ChatFileNavigation workingDir="/repo" enabled>
          <Markdown streaming={streaming}>{text}</Markdown>
        </ChatFileNavigation>,
      )
      return Array.from(container.querySelectorAll('button'), (b) => b.title)
    }
    for (const text of [
      'src/__tests__/unit/a.test.ts:12',
      '/w/pkg/__pycache__/sub/x.py:3',
      '`src`/lib/foo/a.ts:3',
      'packages/<name>/src/a.ts:3',
      'src<!-- x -->/unit/a.ts:3',
      '(~/w/a.ts:3) and (~/w/b.ts:4)',
      'src/**/unit/a.ts:3 and lib/**/unit/b.ts:4',
    ])
      expect(await links(text)).toEqual([])
    expect(await links('**Why:** /w/a.ts:3')).toHaveLength(1)
    expect(await links('one  \n/w/a.ts:3')).toHaveLength(1)
    expect(await links('**/w/a.ts:3** and (*/w/b.ts:4*)')).toHaveLength(2)
    expect(await links('| a |\n| - |\n| x<br>/w/a.ts:3 |')).toHaveLength(1)
    // While it is written, the last number may be half of one.
    for (const end of ['12', '12-', '12-1']) {
      const text = `See /w/a.ts:3, /w/a\\_b.ts:3 and /w/a.ts:${end}`
      expect(await links(text, true)).toEqual([
        expect.stringContaining('/w/a.ts:3 '),
        expect.stringContaining('/w/a_b.ts:3 '),
      ])
    }
    expect(await links('See /w/a.ts:12-15')).toHaveLength(1)
  })
})
