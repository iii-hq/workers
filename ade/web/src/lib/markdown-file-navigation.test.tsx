// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { MessageList } from '@/components/chat/MessageList'
import type { Message } from '@/types/chat'
import type { AgentFolders } from './agent-folders'
import {
  ChatFileNavigation,
  openChatFile,
  resolveChatFile,
} from './file-navigation'
import { SeveralFilesError } from './find-chat-file'
import { Markdown } from './markdown'
import { onPaletteOpenRequest } from './palette/open-request'
import { resetPanelContextForTests, subscribePanelOpen } from './panel-context'
import type { SubAgentFolders } from './sub-agent-folders'
import { registerExtPage } from './ui-slots'

const mocks = vi.hoisted(() => ({
  findChatFile:
    vi.fn<
      (
        path: string,
        folder: string,
        invoke?: undefined,
        worked?: () => Promise<AgentFolders>,
        subAgents?: () => Promise<SubAgentFolders>,
      ) => Promise<string>
    >(),
  subAgentFolders: vi.fn(),
  fetchCallArguments: vi.fn(),
}))
const { findChatFile, fetchCallArguments, subAgentFolders } = mocks
vi.mock('./find-chat-file', async (original) => ({
  ...(await original<typeof import('./find-chat-file')>()),
  findChatFile: mocks.findChatFile,
}))
vi.mock('./sessions/api', () => ({
  fetchCallArguments: mocks.fetchCallArguments,
}))
vi.mock('./sub-agent-folders', () => ({
  subAgentFolders: mocks.subAgentFolders,
}))

let container: HTMLDivElement
let root: Root
const opened = vi.fn()
let removePage: () => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  resetPanelContextForTests()
  opened.mockReset()
  findChatFile
    .mockReset()
    .mockImplementation(async (path, folder) =>
      resolveChatFile({ path }, folder),
    )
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

  it('opens the file a short path means, with its line', async () => {
    findChatFile.mockResolvedValue('/repo/packages/api/src/gate.ts')
    await render(
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>{'See [the gate](gate.ts:12)'}</Markdown>
      </ChatFileNavigation>,
    )
    await click()
    expect(findChatFile.mock.lastCall?.slice(0, 2)).toEqual([
      'gate.ts',
      '/repo',
    ])
    expectFile('/repo/packages/api/src/gate.ts', 12, 12)
  })

  it('tells where the agent worked, also from calls the page left out', async () => {
    fetchCallArguments.mockResolvedValue(new Map([['c1', { cwd: '/other' }]]))
    const messages: Message[] = [
      {
        id: 'e1:0',
        role: 'function-call',
        functionId: 'shell::exec',
        functionCallId: 'c1',
        input: undefined,
        unloaded: true,
        createdAt: 0,
      },
      { id: 'e2', role: 'assistant', content: 'See `gate.ts`', createdAt: 7 },
    ]
    await render(
      <ChatFileNavigation
        chatId="chat"
        workingDir="/repo"
        enabled
        messages={messages}
        historyComplete
      >
        <MessageList messages={messages} />
      </ChatFileNavigation>,
    )
    await click('button[title^="open gate.ts"]')
    expect(await findChatFile.mock.lastCall?.[3]?.()).toEqual({
      folders: ['/other'],
      former: [],
      complete: true,
    })
    expect(fetchCallArguments).toHaveBeenCalledWith('chat', ['e1'])
    // Its sub-agents are asked for only when the lookup wants them.
    expect(subAgentFolders).not.toHaveBeenCalled()
    await findChatFile.mock.lastCall?.[4]?.()
    expect(subAgentFolders).toHaveBeenCalledExactlyOnceWith('chat', 7)
  })

  describe('when several files fit', () => {
    const files = ['/other/web/x.ts', '/repo/api/x.ts']
    const rows = () => [
      ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
    ]
    /** Clicks the link and waits for the menu. */
    async function ask(more: SeveralFilesError['more'] = false) {
      findChatFile.mockRejectedValue(
        new SeveralFilesError(files, '/repo', more, 'x.ts'),
      )
      await render(
        <ChatFileNavigation workingDir="/repo" enabled>
          <Markdown>{'See [the x](x.ts:7)'}</Markdown>
        </ChatFileNavigation>,
      )
      await click()
      await vi.waitFor(() =>
        expect(rows()).toHaveLength(more === 'here' ? 3 : 2),
      )
    }

    it('shows them in a menu, with their folders, and opens the chosen one', async () => {
      const before = 'See the x'
      await ask()
      expect(rows().map((row) => row.textContent)).toEqual([
        'x.ts/other/web',
        'x.tsapi',
      ])
      // Nothing is put into the reply.
      expect(container.textContent).toBe(before)
      expect(document.body.textContent).not.toContain('More files')
      expect(opened).not.toHaveBeenCalled()
      await act(async () => rows()[1].click())
      expectFile('/repo/api/x.ts', 7, 7)
      expect(opened).toHaveBeenCalledTimes(1)
      expect(container.querySelector('[role="alert"]')).toBeNull()
    })

    it('leads to the search when there are more', async () => {
      // Where the search gives the keyboard back to when it closes.
      let opener: Element | null = null
      const searched = vi.fn(() => {
        opener = document.activeElement
      })
      const stop = onPaletteOpenRequest(searched)
      await ask('here')
      expect(rows()[2].textContent).toBe('More files fit: search repo')
      await act(async () => rows()[2].click())
      await vi.waitFor(() =>
        expect(searched).toHaveBeenCalledExactlyOnceWith({ query: '#x.ts' }),
      )
      expect(opened).not.toHaveBeenCalled()
      expect(rows()).toHaveLength(0)
      expect(opener).toBe(container.querySelector('button'))
      stop()
    })

    it('only says so when the search does not find them', async () => {
      await ask('elsewhere')
      const menu = document.querySelector('[role="menu"]')
      const said = menu?.getAttribute('aria-describedby') ?? ''
      expect(document.getElementById(said)?.textContent).toBe(
        'More files may fit',
      )
    })

    it.each([
      ['who writes by now', '<textarea></textarea>', false],
      ['who wrote and came back', '<textarea></textarea>', true],
      ['in the message box', '<p contenteditable tabindex="0"></p>', false],
      ['in the IDE', '<div role="textbox" tabindex="0"></div>', false],
      ['in a page of its own', '<iframe tabindex="0"></iframe>', false],
    ])(
      'opens no menu under the hands of somebody %s',
      async (_, html, back) => {
        document.body.insertAdjacentHTML('beforeend', html)
        const box = document.body.lastElementChild as HTMLElement
        const link = () => container.querySelector('button')
        findChatFile.mockImplementationOnce(async () => {
          box.focus()
          if (back) link()?.focus()
          throw new SeveralFilesError(files, '/repo', false, 'x.ts')
        })
        await render(
          <ChatFileNavigation workingDir="/repo" enabled>
            <Markdown>{'See [the x](x.ts)'}</Markdown>
          </ChatFileNavigation>,
        )
        link()?.focus()
        await click()
        expect(document.activeElement).toBe(back ? link() : box)
        expect(rows()).toHaveLength(0)
        box.remove()
      },
    )

    it('shows the menu when the last one gives the focus back to its own link', async () => {
      const last = document.body.appendChild(document.createElement('button'))
      findChatFile.mockImplementationOnce(async () => {
        last.focus()
        throw new SeveralFilesError(files, '/repo', false, 'x.ts')
      })
      await render(
        <ChatFileNavigation workingDir="/repo" enabled>
          <Markdown>{'See [the x](x.ts)'}</Markdown>
        </ChatFileNavigation>,
      )
      container.querySelector('button')?.focus()
      await click()
      await vi.waitFor(() => expect(rows()).toHaveLength(2))
      last.remove()
    })

    it('shows the menu after the question about the folder', async () => {
      findChatFile.mockRejectedValue(
        new SeveralFilesError(files, '/repo', false, 'x.ts'),
      )
      const messages: Message[] = [
        { id: 'old', role: 'assistant', content: 'See `x.ts`', createdAt: 0 },
      ]
      await render(
        <ChatFileNavigation workingDir="/repo" enabled messages={messages}>
          <MessageList messages={messages} />
        </ChatFileNavigation>,
      )
      const link = container.querySelector<HTMLButtonElement>(
        'button[title^="open x.ts"]',
      )
      link?.focus()
      await act(async () => link?.click())
      const accept = [...document.querySelectorAll('button')].find(
        (button) => button.textContent === 'Open file',
      )
      accept?.focus()
      await act(async () => accept?.click())
      await vi.waitFor(() => expect(rows()).toHaveLength(2))
    })

    it('shows no menu for a link that another click has left behind', async () => {
      let refuse = (_: Error) => {}
      findChatFile.mockReturnValueOnce(
        new Promise((_, reject) => {
          refuse = reject
        }),
      )
      await render(
        <ChatFileNavigation workingDir="/repo" enabled>
          <Markdown>{'See [the x](x.ts) and [the y](/repo/y.ts)'}</Markdown>
        </ChatFileNavigation>,
      )
      await click('button')
      await click('button:nth-of-type(2)')
      expectFile('/repo/y.ts')
      await act(async () =>
        refuse(new SeveralFilesError(files, '/repo', false, 'x.ts')),
      )
      expect(rows()).toHaveLength(0)
      expect(container.querySelector('[role="alert"]')).toBeNull()
    })
  })
})
