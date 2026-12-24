// @vitest-environment jsdom

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { Message as MessageView } from '@/components/chat/Message'
import { MessageList } from '@/components/chat/MessageList'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Message } from '@/types/chat'
import { ChatFileNavigation, openChatFile } from './file-navigation'
import { Markdown } from './markdown'
import { resetPanelContextForTests, subscribePanelOpen } from './panel-context'
import * as slots from './ui-slots'
import { registerExtPage } from './ui-slots'

const mocks = vi.hoisted(() => ({
  connected: new Set<string>(),
  containers: [] as { container: string; state: string }[],
  call: vi.fn(),
  add: vi.fn(),
  composeFile: undefined as string | undefined,
  namespace: undefined as string | undefined,
  started: Promise.resolve(),
  composeChanged: async () => {},
}))
vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<typeof import('@/lib/iii-client')>()),
  getIiiClient: async () => ({
    call: mocks.call,
    connection: {
      composeFile: mocks.composeFile,
      namespace: mocks.namespace,
    },
  }),
}))
vi.mock('@/lib/onboarding/functions', async (original) => ({
  ...(await original<typeof import('@/lib/onboarding/functions')>()),
  awaitFunctions: async () => {},
}))
vi.mock('@/lib/onboarding/api', async (original) => ({
  ...(await original<typeof import('@/lib/onboarding/api')>()),
  installedWorkerNames: async () => mocks.connected,
  addWorkersWithProgress: mocks.add,
  waitForWorkers: (
    ...[, , giveUp]: Parameters<
      typeof import('@/lib/onboarding/api')['waitForWorkers']
    >
  ) =>
    Promise.race([
      mocks.started,
      new Promise((_, reject) => {
        mocks.composeChanged = async () => giveUp?.check().catch(reject)
      }),
    ]),
}))

const registerIde = () =>
  registerExtPage({
    id: 'ide',
    title: 'IDE',
    scope: 'ide',
    path: 'ide/page.js',
    render: () => null,
  })

let container: HTMLDivElement
let root: Root
const opened = vi.fn()
let removePage: () => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  resetPanelContextForTests()
  opened.mockReset()
  mocks.connected = new Set()
  mocks.containers = []
  mocks.composeFile = undefined
  mocks.namespace = undefined
  mocks.started = Promise.resolve()
  mocks.add.mockReset()
  mocks.call.mockReset()
  mocks.call.mockImplementation(async (id: string) =>
    id === 'compose::list'
      ? { projects: [{ file: '/p.yaml', containers: mocks.containers }] }
      : { status: 'ok' },
  )
  removePage = registerIde()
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
    expect(container.querySelector('a')?.getAttribute('href')).toBe('')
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

  it.each([
    ['`src/webhooks/`', '/repo/src/webhooks'],
    ['[hooks](src/webhooks/)', '/repo/src/webhooks'],
    ['[orchard](/home/ana/orchard)', '/home/ana/orchard'],
    // Files as well as folders look like this; the IDE tells them apart.
    ['[Gemfile](/home/ana/orchard/Gemfile)', '/home/ana/orchard/Gemfile'],
    ['[run](/home/ana/orchard/bin/run)', '/home/ana/orchard/bin/run'],
    ['[orchard](file:///home/ana/my%20orchard/)', '/home/ana/my orchard'],
    ['#file(src/webhooks/)', '/repo/src/webhooks'],
  ])('opens the folder %s', async (text, path) => {
    await render(
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>{text}</Markdown>
      </ChatFileNavigation>,
    )
    await click()
    expect(opened).toHaveBeenLastCalledWith(
      expect.objectContaining({
        pageId: 'ide',
        context: { type: 'folder', path },
      }),
    )
    expect(container.querySelector('[role="alert"]')).toBeNull()
  })

  it('opens #file mentions, but not literal code', async () => {
    await render(
      <ChatFileNavigation workingDir="/repo/" enabled>
        <Markdown>
          {
            '#file(src/a.ts:12-40) `#file(src/b.ts)`\n\n```\n#file(src/c.ts)\n```'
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

  it('shares the opener with the composer and refuses unresolved relative files', () => {
    openChatFile({ path: 'src/a.ts', range: { from: 2, to: 4 } }, '/repo')
    expectFile('/repo/src/a.ts', 2, 4)
    openChatFile({ path: '/repo/b.ts' }, null)
    expectFile('/repo/b.ts')
    expect(() => openChatFile({ path: '/' }, '/repo')).toThrow()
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

  describe('without the IDE', () => {
    const link = (
      <ChatFileNavigation workingDir="/repo" enabled>
        <Markdown>{'[file](a.ts) [other](b.ts)'}</Markdown>
      </ChatFileNavigation>
    )
    const dialog = () => document.querySelector('[role="alertdialog"]')
    const answer = (label: string) =>
      act(async () => {
        Array.from(dialog()?.querySelectorAll('button') ?? [])
          .find((button) => button.textContent === label)
          ?.click()
      })
    beforeEach(() => removePage())

    it('offers to add it, and opens the file once it is there', async () => {
      let added = () => {}
      mocks.add.mockImplementation(
        (_: string[], report: (progress: { note: string }) => void) => {
          report({ note: 'Downloading ide' })
          return new Promise<void>((resolve) => {
            added = resolve
          })
        },
      )
      await render(link)
      await click()
      expect(dialog()?.textContent).toContain('Add the IDE to open files?')
      expect(mocks.add).not.toHaveBeenCalled()
      await answer('Add the IDE')
      expect(mocks.add).toHaveBeenCalledWith(['ide'], expect.anything())
      expect(container.querySelector('[role="status"]')?.textContent).toBe(
        'Downloading ide…',
      )
      expect(opened).not.toHaveBeenCalled()
      await act(async () => {
        added()
        removePage = registerIde()
      })
      expectFile('/repo/a.ts')
      expect(opened).toHaveBeenCalledTimes(1)
      expect(container.querySelector('[role="status"]')).toBeNull()
    })

    it('adds nothing when the offer is declined', async () => {
      await render(link)
      await click()
      await answer('Cancel')
      expect(mocks.add).not.toHaveBeenCalled()
      expect(opened).not.toHaveBeenCalled()
      expect(container.querySelector('[role="alert"]')).toBeNull()
    })

    it('starts a stopped one instead of adding it again', async () => {
      mocks.containers = [{ container: 'ide', state: 'stopped' }]
      await render(link)
      await click()
      expect(dialog()?.textContent).toContain('Start the IDE to open files?')
      await answer('Start the IDE')
      expect(mocks.call).toHaveBeenCalledWith(
        'compose::up',
        { file: '/p.yaml', container: 'ide' },
        expect.anything(),
      )
      await act(async () => {
        removePage = registerIde()
      })
      expectFile('/repo/a.ts')
      expect(mocks.add).not.toHaveBeenCalled()
    })

    it('waits without asking for one that is coming up', async () => {
      mocks.connected = new Set(['ide'])
      await render(link)
      await click()
      expect(dialog()).toBeNull()
      expect(container.querySelector('[role="status"]')?.textContent).toBe(
        'Loading the IDE…',
      )
      // A second file clicked meanwhile is the one that opens.
      await act(async () => {
        container.querySelectorAll<HTMLButtonElement>('button')[1].click()
      })
      await act(async () => {
        removePage = registerIde()
      })
      expectFile('/repo/b.ts')
      expect(opened).toHaveBeenCalledTimes(1)
    })

    it('says so when Compose does not answer, and offers nothing', async () => {
      mocks.call.mockRejectedValue(new Error('timed out'))
      await render(link)
      await click()
      expect(dialog()?.textContent).toContain('did not answer: timed out')
      expect(container.querySelector('[role="status"]')).toBeNull()
      expect(dialog()?.textContent).not.toContain('Add the IDE')
      expect(mocks.add).not.toHaveBeenCalled()
    })

    it("leaves another project's IDE alone", async () => {
      mocks.composeFile = '/mine.yaml'
      mocks.containers = [{ container: 'ide', state: 'stopped' }]
      await render(link)
      await click()
      expect(dialog()?.textContent).toContain('Add the IDE to open files?')
    })

    it('says that the worker brings more than a viewer', async () => {
      for (const containers of [[], [{ container: 'ide', state: 'stopped' }]]) {
        mocks.containers = containers
        await render(link)
        await click()
        expect(dialog()?.textContent).toContain('functions to run commands')
        await act(() => root.unmount())
        root = createRoot(container)
      }
    })

    it.each(['mine', undefined])(
      'tells projects apart by namespace where no file is known (own: %s)',
      async (own) => {
        mocks.namespace = own
        mocks.call.mockResolvedValue({
          projects: [
            {
              file: '/p.yaml',
              namespace: 'other',
              containers: [{ container: 'ide', state: 'stopped' }],
            },
          ],
        })
        await render(link)
        await click()
        expect(dialog()?.textContent).toContain('Add the IDE to open files?')
      },
    )

    it('says what it does while it looks', async () => {
      mocks.call.mockReturnValue(new Promise(() => {}))
      await render(link)
      await click()
      expect(container.querySelector('[role="status"]')?.textContent).toBe(
        'Checking the IDE…',
      )
      // A second file takes over: only beside it.
      await act(async () => {
        container.querySelectorAll<HTMLButtonElement>('button')[1].click()
      })
      const notes = container.querySelectorAll('[role="status"]')
      expect(notes).toHaveLength(1)
      expect(notes[0].previousElementSibling?.textContent).toBe('other')
    })

    it('stops waiting for an IDE that went down while it started', async () => {
      mocks.containers = [{ container: 'ide', state: 'starting' }]
      mocks.started = new Promise(() => {})
      await render(link)
      await click()
      await act(() => mocks.composeChanged())
      expect(dialog()).toBeNull()
      mocks.containers = [{ container: 'ide', state: 'failed' }]
      await act(() => mocks.composeChanged())
      expect(dialog()?.textContent).toContain('stopped while it was starting')
    })

    it('shows the status beside the file that will open, not the earlier one', async () => {
      mocks.connected = new Set(['ide'])
      await render(link)
      await click()
      await act(async () => {
        container.querySelectorAll<HTMLButtonElement>('button')[1].click()
      })
      const notes = container.querySelectorAll('[role="status"]')
      expect(notes).toHaveLength(1)
      expect(notes[0].previousElementSibling?.textContent).toBe('other')
      await act(async () => {
        removePage = registerIde()
      })
    })

    it('offers it for a file chip under a reply too, and says a failure there', async () => {
      const reply = (path: string): ReactNode => (
        <TooltipProvider>
          <ChatFileNavigation workingDir={null} enabled>
            <MessageView
              message={{
                id: 'm1',
                role: 'assistant',
                content: 'Done.',
                createdAt: 1,
              }}
              turnDurationMs={1000}
              changedFiles={[
                {
                  path,
                  name: 'a.ts',
                  additions: 1,
                  deletions: 0,
                  kind: 'write',
                },
              ]}
            />
          </ChatFileNavigation>
        </TooltipProvider>
      )
      await render(reply('/repo/a.ts'))
      await click('.chat-reply-chip')
      expect(dialog()?.textContent).toContain('Add the IDE to open files?')
      await answer('Cancel')
      await render(reply('a.ts'))
      await click('.chat-reply-chip')
      expect(container.querySelector('[role="alert"]')?.textContent).toContain(
        'original folder',
      )
    })

    it('refuses a reference it cannot place before it offers anything', async () => {
      await render(
        <ChatFileNavigation workingDir={null} enabled>
          <Markdown>{'[file](a.ts)'}</Markdown>
        </ChatFileNavigation>,
      )
      await click()
      expect(dialog()).toBeNull()
      expect(container.querySelector('[role="alert"]')?.textContent).toContain(
        'original folder',
      )
    })

    it('asks before trying again adds what nobody agreed to', async () => {
      mocks.containers = [{ container: 'ide', state: 'starting' }]
      const timeout = vi.spyOn(slots, 'whenExtPage').mockResolvedValue(false)
      await render(link)
      await click()
      expect(dialog()?.textContent).toContain('its page did not load')
      mocks.containers = []
      await answer('Try again')
      expect(dialog()?.textContent).toContain('Add the IDE to open files?')
      expect(mocks.add).not.toHaveBeenCalled()
      timeout.mockRestore()
    })

    it("opens the file although the chat's folder changed meanwhile", async () => {
      mocks.connected = new Set(['ide'])
      const chat = (dir: string) => (
        <ChatFileNavigation workingDir={dir} enabled>
          <Markdown>{'[file](a.ts)'}</Markdown>
        </ChatFileNavigation>
      )
      await render(chat('/repo'))
      await click()
      await render(chat('/moved'))
      await act(async () => {
        removePage = registerIde()
      })
      expectFile('/repo/a.ts')
    })

    it('keeps the status after a double click', async () => {
      mocks.connected = new Set(['ide'])
      await render(link)
      await click()
      await click()
      expect(container.querySelector('[role="status"]')).not.toBeNull()
      await act(async () => {
        removePage = registerIde()
      })
      expect(opened).toHaveBeenCalledTimes(1)
    })

    it('says why it failed, and tries again', async () => {
      mocks.add.mockRejectedValueOnce(new Error('no space left'))
      await render(link)
      await click()
      await answer('Add the IDE')
      expect(dialog()?.textContent).toContain('no space left')
      mocks.add.mockImplementationOnce(async () => {
        removePage = registerIde()
      })
      await answer('Try again')
      expectFile('/repo/a.ts')
    })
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
})
