// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Message } from '@/types/chat'
import { onComposerAttach, registerComposer } from './composer-insert'
import type { DownloadOptions } from './download-file'
import { ChatFileNavigation, FileMessageContext } from './file-navigation'
import { Markdown } from './markdown'
import { resetPanelContextForTests, subscribePanelOpen } from './panel-context'
import { registerExtPage } from './ui-slots'

const {
  downloadFile,
  readFileBlob,
  saveBlob,
  copyTextToClipboard,
  lastChangeOf,
} = vi.hoisted(() => ({
  lastChangeOf: vi.fn<(path: string, chat: string) => Promise<unknown>>(),
  readFileBlob:
    vi.fn<
      (
        path: string,
        type: string,
        options?: DownloadOptions,
      ) => Promise<Blob | null>
    >(),
  saveBlob: vi.fn<(blob: Blob, name: string) => void>(),
  downloadFile:
    vi.fn<(path: string, options?: DownloadOptions) => Promise<void>>(),
  copyTextToClipboard: vi.fn<(text: string) => Promise<boolean>>(),
}))
vi.mock('./last-change', () => ({ lastChangeOf }))
vi.mock('./save-blob', () => ({ saveBlob }))
vi.mock('./download-file', () => ({ downloadFile, readFileBlob }))
vi.mock('./clipboard', () => ({ copyTextToClipboard }))

let container: HTMLDivElement
let root: Root
const opened = vi.fn()
let removePage: () => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  resetPanelContextForTests()
  opened.mockReset()
  lastChangeOf.mockReset().mockResolvedValue(null)
  downloadFile.mockReset().mockResolvedValue()
  copyTextToClipboard.mockReset().mockResolvedValue(true)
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

async function reply(markdown: string) {
  await act(() =>
    root.render(
      <ChatFileNavigation chatId="chat" workingDir="/work" enabled>
        <Markdown>{markdown}</Markdown>
      </ChatFileNavigation>,
    ),
  )
  const button = container.querySelector('button')
  if (!button) throw new Error('no file link')
  return button
}

const rows = () => [
  ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
]
const labels = () => rows().map((row) => row.textContent)

async function rightClick(button: HTMLElement) {
  const event = new MouseEvent('contextmenu', {
    bubbles: true,
    cancelable: true,
    clientX: 20,
    clientY: 30,
  })
  await act(async () => void button.dispatchEvent(event))
  return event
}

async function choose(label: string) {
  const row = rows().find(({ textContent }) => textContent === label)
  if (!row) throw new Error(`no row "${label}" in ${labels().join(', ')}`)
  await act(async () => row.click())
}

describe('a link to a picture', () => {
  const viewer = () => document.querySelector('[data-image-viewer-root]')
  const control = (label: string) =>
    document.querySelector<HTMLButtonElement>(`[aria-label="${label}"]`)
  const createObjectURL = vi.fn(() => 'blob:picture')
  const revokeObjectURL = vi.fn()

  beforeEach(() => {
    readFileBlob.mockReset()
    saveBlob.mockReset()
    revokeObjectURL.mockReset()
    vi.stubGlobal(
      'URL',
      Object.assign(URL, { createObjectURL, revokeObjectURL }),
    )
    vi.stubGlobal('matchMedia', () => ({ matches: false }))
  })

  it.each([
    '[the picture](out/senders.png)',
    '![Senders](/home/me/work/out/senders.PNG)',
  ])('opens over the chat at a click: %s', async (link) => {
    const bytes = new Blob(['picture'])
    let arrive: (blob: Blob) => void = () => {}
    readFileBlob.mockReturnValue(new Promise((resolve) => (arrive = resolve)))
    const button = await reply(link)
    expect(readFileBlob).not.toHaveBeenCalled()
    await act(async () => button.click())
    expect(opened).not.toHaveBeenCalled()
    expect(readFileBlob.mock.calls[0][0]).toMatch(/\/work\/out\/senders\.png$/i)
    expect(readFileBlob.mock.calls[0][1]).toBe('image/png')
    expect(viewer()?.textContent).toContain('Loading image')
    expect(control('Add to message')?.disabled).toBe(true)
    await act(async () => arrive(bytes))
    expect(viewer()?.querySelector('img')?.src).toBe('blob:picture')
    await rightClick(
      document.querySelector('[data-image-viewer-root] img') as HTMLElement,
    )
    await choose('Save image')
    expect(saveBlob.mock.calls[0][0]).toBe(bytes)
    await act(async () => control('Close')?.click())
    expect(viewer()).toBeNull()
    expect(revokeObjectURL).toHaveBeenCalledWith('blob:picture')
  })

  it('goes into this chat’s message, not another’s, and only at a click', async () => {
    const picture = new Blob(['picture'], { type: 'image/png' })
    readFileBlob.mockResolvedValue(picture)
    const taken = { own: vi.fn(), other: vi.fn() }
    const leave = [
      registerComposer('own', 'chat'),
      registerComposer('other', 'another'),
      onComposerAttach(taken.own, 'own'),
      onComposerAttach(taken.other, 'other'),
    ]
    const button = await reply('[the picture](out/senders.png)')
    await act(async () => button.click())
    expect(taken.own).not.toHaveBeenCalled()
    await act(async () => control('Add to message')?.click())
    const [[[file]]] = taken.own.mock.calls
    expect([file.name, file.type, await file.text()]).toEqual([
      'out/senders.png',
      'image/png',
      'picture',
    ])
    expect(taken.other).not.toHaveBeenCalled()
    expect(viewer()?.textContent).toContain('Added to the message')
    for (const each of leave) each()
    await act(async () => control('Add to message')?.click())
    expect(viewer()?.textContent).toContain('Not added')
    expect(taken.own).toHaveBeenCalledTimes(1)
  })

  it('has its full path in a chat that has moved to another folder', async () => {
    readFileBlob.mockResolvedValue(new Blob(['picture']))
    const taken = vi.fn()
    const leave = [
      registerComposer('own', 'chat'),
      onComposerAttach(taken, 'own'),
    ]
    const messages: Message[] = [
      { id: 'before', role: 'assistant', createdAt: 0, content: '' },
      {
        id: 'move',
        role: 'system',
        kind: 'working-dir',
        createdAt: 1,
        content: '',
        scope: { path: '/new', previousPath: '/work', cause: 'selected' },
      },
      { id: 'after', role: 'assistant', createdAt: 2, content: '' },
    ]
    const add = async (messageId: string) => {
      await act(() =>
        root.render(
          <ChatFileNavigation
            chatId="chat"
            workingDir="/new"
            enabled
            messages={messages}
            historyComplete
          >
            <FileMessageContext.Provider value={messageId}>
              <Markdown>[the picture](out/a.png)</Markdown>
            </FileMessageContext.Provider>
          </ChatFileNavigation>,
        ),
      )
      await act(async () => container.querySelector('button')?.click())
      await act(async () => control('Add to message')?.click())
      await act(async () => control('Close')?.click())
    }
    await add('before')
    await add('after')
    expect(taken.mock.calls.map(([[file]]) => file.name)).toEqual([
      '/work/out/a.png',
      'out/a.png',
    ])
    for (const each of leave) each()
  })

  it('can go to the IDE from there', async () => {
    readFileBlob.mockResolvedValue(new Blob(['picture']))
    const button = await reply('[the picture](out/senders.png)')
    await act(async () => button.click())
    await rightClick(
      document.querySelector('[data-image-viewer-root] img') as HTMLElement,
    )
    await choose('Open in file viewer')
    expect(viewer()).toBeNull()
    expect(opened).toHaveBeenCalledTimes(1)
  })

  it('says why it can’t be shown, and stops reading when it is closed', async () => {
    readFileBlob.mockRejectedValueOnce(new Error('It is gone.'))
    const button = await reply('[the picture](out/senders.png)')
    await act(async () => button.click())
    expect(viewer()?.textContent).toContain('It is gone.')
    await act(async () => control('Close')?.click())
    readFileBlob.mockReturnValue(new Promise(() => {}))
    await act(async () => button.click())
    await act(async () => control('Close')?.click())
    expect(readFileBlob.mock.calls[1][2]?.signal?.aborted).toBe(true)
  })
})

describe('the menu of a file link', () => {
  it('opens at a right click, instead of the browser’s', async () => {
    const button = await reply('See [the picture](/work/out/senders.png).')
    const event = await rightClick(button)
    expect(event.defaultPrevented).toBe(true)
    expect(labels()).toEqual([
      'Show in IDE',
      'Download',
      'Copy relative path',
      'Copy full path',
    ])
    expect(opened).not.toHaveBeenCalled()
    await choose('Download')
    expect(downloadFile.mock.calls[0][0]).toBe('/work/out/senders.png')
  })

  it('leaves a click on a file the IDE can show as it was', async () => {
    const button = await reply('See [the notes](out/senders.md).')
    await act(async () => button.click())
    expect(opened).toHaveBeenCalledTimes(1)
    expect(rows()).toEqual([])
  })

  it.each(['[all of them](out/shots.zip)', '`out/shots.zip`'])(
    'opens at a click on an archive: %s',
    async (link) => {
      const button = await reply(`They are here: ${link}`)
      expect(button.getAttribute('aria-haspopup')).toBe('menu')
      await act(async () => button.click())
      expect(opened).not.toHaveBeenCalled()
      expect(labels()[0]).toBe('Show in IDE')
      await choose('Download')
      expect(downloadFile.mock.calls[0][0]).toBe('/work/out/shots.zip')
    },
  )

  it('is there for a picture the page can’t load itself', async () => {
    const button = await reply('![Senders](/home/me/out/senders.png)')
    await rightClick(button)
    expect(labels()).toEqual(['Show in IDE', 'Download', 'Copy full path'])
  })

  it('opens what the chat changed in the file, if it did', async () => {
    const turn = { sessionId: 'chat', turnId: 't7' }
    lastChangeOf.mockResolvedValue({ ...turn, path: '/work/src/app.ts' })
    const button = await reply('See [the app](src/app.ts:12).')
    await rightClick(button)
    expect(lastChangeOf).toHaveBeenCalledWith('/work/src/app.ts', 'chat')
    await choose('Open diff')
    expect(opened).toHaveBeenLastCalledWith(
      expect.objectContaining({
        pageId: 'ide',
        context: { type: 'file', path: '/work/src/app.ts', turn },
      }),
    )
  })

  it('does not wait long to know', async () => {
    lastChangeOf.mockReturnValue(new Promise(() => {}))
    const button = await reply('See [the app](src/app.ts).')
    await rightClick(button)
    await act(() => new Promise((resolve) => setTimeout(resolve, 250)))
    expect(labels()[0]).toBe('Download')
  })

  it('copies the path with its line', async () => {
    const button = await reply('[here](src/app.ts:12)')
    await rightClick(button)
    await choose('Copy relative path')
    expect(copyTextToClipboard).toHaveBeenLastCalledWith('src/app.ts:12')
    await rightClick(button)
    await choose('Copy full path')
    expect(copyTextToClipboard).toHaveBeenLastCalledWith('/work/src/app.ts:12')
  })

  it('says how far a large download is, and stops it', async () => {
    let options: DownloadOptions | undefined
    downloadFile.mockImplementation((_path, given) => {
      options = given
      return new Promise(() => {})
    })
    const button = await reply('[all of them](out/shots.zip)')
    await act(async () => button.click())
    await choose('Download')
    expect(container.querySelector('[role="status"]')).toBeNull()
    await act(async () => options?.onProgress?.(1, 3))
    expect(container.querySelector('[role="status"]')?.textContent).toBe(
      'Downloading, 33%',
    )
    await act(async () => button.click())
    await choose('Cancel download')
    expect(options?.signal?.aborted).toBe(true)
    expect(container.querySelector('[role="status"]')).toBeNull()
  })

  it('says beside the link why a download failed', async () => {
    downloadFile.mockRejectedValue(new Error('No such file'))
    const button = await reply('[all of them](out/shots.zip)')
    await act(async () => button.click())
    await choose('Download')
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(
      'No such file',
    )
  })

  it('is not there where links open nothing', async () => {
    await act(() => root.render(<Markdown>`out/shots.zip`</Markdown>))
    expect(container.querySelector('button')).toBeNull()
  })
})
