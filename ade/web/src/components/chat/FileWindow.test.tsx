// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { MOBILE_LAYOUT_QUERY } from '@/hooks/use-media-query'
import {
  onComposerFocusRequest,
  requestComposerFocus,
} from '@/lib/composer-insert'
import { saveFileLinkTarget } from '@/lib/file-link-target'
import { ChatFileNavigation, openChatFile } from '@/lib/file-navigation'
import { closeFileWindow } from '@/lib/file-window'
import { Markdown } from '@/lib/markdown'
import {
  getPanelContext,
  requestScreenOpen,
  resetPanelContextForTests,
  subscribePanelOpen,
} from '@/lib/panel-context'
import { registerExtPage } from '@/lib/ui-slots'
import { ExtPage } from '@/pages/Ext'
import type { PageRenderProps } from '@/types/injectable-ui'
import { FileWindowHost } from './FileWindow'

/** The IDE page: says which file it was handed, and can hold an edit. */
function IdePage({
  paneId,
  panelContext,
  setDirty,
  transient,
  reportShown,
}: PageRenderProps) {
  const file = panelContext?.context as { path: string; line?: number } | null
  return (
    <div data-ide={paneId} data-transient={transient}>
      <output>{file ? `${file.path}:${file.line ?? ''}` : 'nothing'}</output>
      <button type="button" data-edit="" onClick={() => setDirty?.('a.ts')}>
        Edit
      </button>
      <button
        type="button"
        data-other=""
        onClick={() => reportShown?.({ type: 'file', path: '/repo/other.ts' })}
      >
        Other file
      </button>
      <button
        type="button"
        data-linked=""
        onClick={() => reportShown?.({ type: 'file', path: '/repo/src/a.ts' })}
      >
        Linked file
      </button>
      <button
        type="button"
        data-home=""
        onClick={() =>
          reportShown?.({ type: 'file', path: '/home/ada/n/a.md' })
        }
      >
        File in the home folder
      </button>
      <button
        type="button"
        data-same-end=""
        onClick={() =>
          reportShown?.({ type: 'file', path: '/home/ada/old/n/a.md' })
        }
      >
        One that ends alike
      </button>
    </div>
  )
}

let container: HTMLDivElement
let root: Root
let removePage: () => void
let phone = false
const openedBeside = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  phone = false
  vi.stubGlobal('matchMedia', (query: string) =>
    Object.assign(new EventTarget(), {
      matches: phone && query === MOBILE_LAYOUT_QUERY,
    }),
  )
  localStorage.clear()
  resetPanelContextForTests()
  openedBeside.mockReset()
  subscribePanelOpen(openedBeside)
  removePage = registerExtPage({
    id: 'ide',
    title: 'IDE',
    scope: 'ide',
    path: 'ide/page.js',
    render: IdePage,
  })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => closeFileWindow())
  await act(async () => root.unmount())
  container.remove()
  removePage()
  resetPanelContextForTests()
  localStorage.clear()
  vi.unstubAllGlobals()
})

/** A chat with two file links, the IDE beside it, and the window's host. */
async function showChat(chatId = 'chat-1') {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatFileNavigation
          key={chatId}
          chatId={chatId}
          workingDir="/repo"
          enabled
        >
          <Markdown>{'[one](src/a.ts#L3) [two](src/b.ts)'}</Markdown>
        </ChatFileNavigation>
        <ExtPage pageId="ide" paneId="beside" />
        <FileWindowHost />
      </TooltipProvider>,
    ),
  )
}

const link = (name: string) => {
  const found = Array.from(
    container.querySelectorAll<HTMLButtonElement>('button'),
  ).find((button) => button.textContent?.includes(name))
  if (!found) throw new Error(`no link ${name}`)
  return found
}
async function click(button: HTMLElement | null | undefined) {
  if (!button) throw new Error('nothing to click')
  await act(async () => {
    button.focus()
    button.click()
  })
}
const fileWindow = () =>
  document.querySelector<HTMLElement>('[role="dialog"][data-open]')
const question = () =>
  document.querySelector<HTMLElement>('[role="alertdialog"][data-open]')
const inWindow = () => fileWindow()?.querySelector('output')?.textContent
const beside = () =>
  container.querySelector('[data-ide="beside"] output')?.textContent
const button = (within: HTMLElement | null, label: string) =>
  Array.from(within?.querySelectorAll<HTMLButtonElement>('button') ?? []).find(
    (candidate) => candidate.textContent === label,
  )
async function pressEscape() {
  await act(async () => {
    ;(document.activeElement ?? document.body).dispatchEvent(
      new KeyboardEvent('keydown', {
        key: 'Escape',
        bubbles: true,
        cancelable: true,
      }),
    )
  })
}

describe('a file link in a chat', () => {
  it('opens in the panel beside the chat unless the person chose the window', async () => {
    await showChat()
    await click(link('one'))
    expect(fileWindow()).toBeNull()
    expect(beside()).toBe('/repo/src/a.ts:3')
  })

  it('opens in the window and leaves the panel as it was', async () => {
    await showChat()
    await click(link('two'))
    openedBeside.mockReset()
    const before = getPanelContext('ide')

    // The choice counts from the next click, without a reload.
    act(() => saveFileLinkTarget('window'))
    await click(link('one'))
    expect(inWindow()).toBe('/repo/src/a.ts:3')
    expect(beside()).toBe('/repo/src/b.ts:')
    expect(getPanelContext('ide')).toBe(before)
    expect(openedBeside).not.toHaveBeenCalled()
  })

  it('keeps the line of a file in the home folder, whose place the page knows', async () => {
    saveFileLinkTarget('window')
    await act(async () =>
      root.render(
        <TooltipProvider>
          <ChatFileNavigation chatId="home" workingDir="/repo" enabled>
            <Markdown>{'[one](~/n/a.md:12)'}</Markdown>
          </ChatFileNavigation>
          <ExtPage pageId="ide" paneId="beside" />
          <FileWindowHost />
        </TooltipProvider>,
      ),
    )
    await click(link('one'))
    const name = () => fileWindow()?.querySelector('h2')?.textContent
    expect(name()).toBe('~/n/a.md')
    await click(fileWindow()?.querySelector<HTMLElement>('[data-home]'))
    expect(name()).toBe('~/n/a.md')
    // Another file whose path ends like that is another file.
    const press = (mark: string) =>
      click(fileWindow()?.querySelector<HTMLElement>(`[${mark}]`))
    await press('data-same-end')
    expect(name()).toBe('/home/ada/old/n/a.md')
    await press('data-home')
    await click(button(fileWindow(), 'Open in panel'))
    expect(beside()).toBe('/repo/~/n/a.md:12')
    expect(getPanelContext('ide')?.context).toMatchObject({
      homePath: '~/n/a.md',
    })
  })

  it('gives every window an id of its own, for the page to keep nothing under', async () => {
    saveFileLinkTarget('window')
    await showChat()
    const page = () => fileWindow()?.querySelector<HTMLElement>('[data-ide]')
    await click(link('one'))
    const first = page()?.dataset.ide
    expect(first).toMatch(/^window:/)
    expect(page()?.dataset.transient).toBe('true')
    await pressEscape()
    await click(link('one'))
    expect(page()?.dataset.ide).toMatch(/^window:/)
    expect(page()?.dataset.ide).not.toBe(first)
  })

  it('keeps the focus after the question about the folder', async () => {
    saveFileLinkTarget('window')
    // A message without a recorded folder: a relative link asks first.
    await act(async () =>
      root.render(
        <TooltipProvider>
          <ChatFileNavigation
            chatId="old"
            workingDir="/repo"
            enabled
            messages={[]}
          >
            <Markdown>{'[one](src/a.ts)'}</Markdown>
          </ChatFileNavigation>
          <FileWindowHost />
        </TooltipProvider>,
      ),
    )
    await click(link('one'))
    const refocused = vi.spyOn(link('one'), 'focus')
    await click(button(question(), 'Open file'))
    expect(inWindow()).toBe('/repo/src/a.ts:')
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50))
    })
    expect(question()).toBeNull()
    expect(refocused).not.toHaveBeenCalled()
    expect(fileWindow()?.contains(document.activeElement)).toBe(true)
  })

  it('keeps the panel on a phone', async () => {
    phone = true
    saveFileLinkTarget('window')
    await showChat()
    await click(link('one'))
    expect(fileWindow()).toBeNull()
    expect(beside()).toBe('/repo/src/a.ts:3')
  })

  it('keeps the panel for a file opened from outside the messages', async () => {
    saveFileLinkTarget('window')
    await showChat()
    await act(async () => openChatFile({ path: '/repo/c.ts' }, null))
    expect(fileWindow()).toBeNull()
    expect(beside()).toBe('/repo/c.ts:')
  })
})

describe('the window over the chat', () => {
  beforeEach(async () => {
    saveFileLinkTarget('window')
    await showChat()
    await click(link('one'))
    expect(inWindow()).toBe('/repo/src/a.ts:3')
  })

  const edit = () =>
    click(fileWindow()?.querySelector<HTMLElement>('[data-edit]'))

  it('moves its file, on its line, to the panel', async () => {
    await click(button(fileWindow(), 'Open in panel'))
    expect(fileWindow()).toBeNull()
    expect(beside()).toBe('/repo/src/a.ts:3')
    expect(openedBeside).toHaveBeenCalledTimes(1)
  })

  it('moves the file on screen, and is named after it', async () => {
    const press = (mark: string) =>
      click(fileWindow()?.querySelector<HTMLElement>(`[${mark}]`))
    const name = () => fileWindow()?.querySelector('h2')?.textContent
    expect(name()).toBe('/repo/src/a.ts')
    await press('data-other')
    expect(name()).toBe('/repo/other.ts')
    // Back on the linked file, its line counts again.
    await press('data-linked')
    expect(name()).toBe('/repo/src/a.ts')
    await press('data-other')
    await click(button(fileWindow(), 'Open in panel'))
    expect(beside()).toBe('/repo/other.ts:')
  })

  it('forgets what was on screen when another link comes', async () => {
    await click(fileWindow()?.querySelector<HTMLElement>('[data-other]'))
    await click(link('two'))
    await click(button(fileWindow(), 'Open in panel'))
    expect(beside()).toBe('/repo/src/b.ts:')
  })

  it('shows the file of a second link in the same page', async () => {
    const page = fileWindow()?.querySelector('[data-ide]')
    await click(link('two'))
    expect(inWindow()).toBe('/repo/src/b.ts:')
    expect(fileWindow()?.querySelector('[data-ide]')).toBe(page)
  })

  it('closes on Escape and returns the focus to the link', async () => {
    await pressEscape()
    expect(fileWindow()).toBeNull()
    await vi.waitFor(() => expect(document.activeElement).toBe(link('one')))
  })

  it('ignores the second click of a double click, then closes on one outside', async () => {
    const pressOutside = () =>
      act(async () => {
        document
          .querySelector<HTMLElement>('[data-slot="dialog-overlay"]')
          ?.click()
      })
    await pressOutside()
    expect(fileWindow()).not.toBeNull()
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 600))
    })
    await pressOutside()
    expect(fileWindow()).toBeNull()
  })

  describe('when its page adds to the composer behind it', () => {
    let composer: HTMLTextAreaElement
    let offComposer: () => void
    beforeEach(() => {
      composer = document.createElement('textarea')
      container.append(composer)
      offComposer = onComposerFocusRequest(() => composer.focus())
    })
    afterEach(() => {
      offComposer()
      composer.remove()
    })
    const addToChat = () =>
      act(async () => {
        requestComposerFocus()
        // The window answers in the next frame.
        await new Promise((resolve) => setTimeout(resolve, 50))
      })

    it('gives way to it', async () => {
      await addToChat()
      expect(fileWindow()).toBeNull()
      expect(document.activeElement).toBe(composer)
    })

    it('asks first with unsaved work, and keeps the focus if it stays', async () => {
      await edit()
      await addToChat()
      expect(question()).not.toBeNull()
      expect(document.activeElement).not.toBe(composer)
      await click(button(question(), 'Keep working'))
      await vi.waitFor(() =>
        expect(fileWindow()?.contains(document.activeElement)).toBe(true),
      )
    })
  })

  it('asks before unsaved work is lost', async () => {
    await edit()
    await pressEscape()
    expect(question()?.textContent).toContain('Unsaved work')
    await click(button(question(), 'Keep working'))
    expect(inWindow()).toBe('/repo/src/a.ts:3')

    await click(button(fileWindow(), 'Open in panel'))
    expect(openedBeside).not.toHaveBeenCalled()
    await click(button(question(), 'Close and discard'))
    expect(fileWindow()).toBeNull()
    expect(openedBeside).toHaveBeenCalledTimes(1)
  })

  it('closes when the chat it was opened from is left', async () => {
    await showChat('chat-2')
    expect(fileWindow()).toBeNull()
  })

  it('asks first when the chat is left with unsaved work', async () => {
    await edit()
    await showChat('chat-2')
    expect(fileWindow()).not.toBeNull()
    await click(button(question(), 'Close and discard'))
    expect(fileWindow()).toBeNull()
  })

  it('gives way to what its page opens beside the chat', async () => {
    await act(async () => requestScreenOpen({ screen: 'chat' }))
    expect(fileWindow()).toBeNull()
  })
})
