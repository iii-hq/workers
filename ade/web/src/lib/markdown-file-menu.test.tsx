// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { DownloadOptions } from './download-file'
import { ChatFileNavigation } from './file-navigation'
import { Markdown } from './markdown'
import { resetPanelContextForTests, subscribePanelOpen } from './panel-context'
import { registerExtPage } from './ui-slots'

const { downloadFile, copyTextToClipboard, lastChangeOf } = vi.hoisted(() => ({
  lastChangeOf: vi.fn<(path: string, chat: string) => Promise<unknown>>(),
  downloadFile:
    vi.fn<(path: string, options?: DownloadOptions) => Promise<void>>(),
  copyTextToClipboard: vi.fn<(text: string) => Promise<boolean>>(),
}))
vi.mock('./last-change', () => ({ lastChangeOf }))
vi.mock('./download-file', () => ({ downloadFile }))
vi.mock('./clipboard', () => ({ copyTextToClipboard }))

let container: HTMLDivElement
let root: Root
const opened = vi.fn()
let removePage: () => void

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // jsdom has no DOMRect.
  vi.stubGlobal(
    'DOMRect',
    class {
      width = 0
      height = 0
      constructor(
        public x = 0,
        public y = 0,
      ) {}
    },
  )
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

describe('the menu of a file link', () => {
  it('opens at a right click, instead of the browser’s', async () => {
    const button = await reply('See [the picture](/work/out/senders.png).')
    const event = await rightClick(button)
    expect(event.defaultPrevented).toBe(true)
    expect(labels()).toEqual([
      'Download',
      'Copy relative path',
      'Copy full path',
    ])
    expect(opened).not.toHaveBeenCalled()
    await choose('Download')
    expect(downloadFile.mock.calls[0][0]).toBe('/work/out/senders.png')
  })

  it('leaves a click on a file the IDE can show as it was', async () => {
    const button = await reply('See [the picture](out/senders.png).')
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
    expect(labels()).toEqual(['Download', 'Copy full path'])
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
