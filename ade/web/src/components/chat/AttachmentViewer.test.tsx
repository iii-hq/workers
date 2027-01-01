// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import { AttachmentChip } from './AttachmentChip'
import { SentPictures } from './pictures/SentPictures'

const { loadAttachment, saveBlob } = vi.hoisted(() => ({
  saveBlob: vi.fn<(blob: Blob, name: string) => void>(),
  loadAttachment: vi.fn<(session: string, id: string) => Promise<unknown>>(),
}))
vi.mock('@/lib/attachments/attachment-cache', () => ({
  loadAttachment,
  peekAttachment: () => undefined,
}))

vi.mock('@/lib/save-blob', () => ({ saveBlob }))

const picture = (id: string, over: Partial<Attachment> = {}): Attachment => ({
  id,
  name: `${id}.png`,
  type: 'image/png',
  size: 2048,
  dataUrl: `data:image/png;base64,${id}`,
  ...over,
})

let box: HTMLElement
let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({ matches: false }))
  loadAttachment.mockReset()
  box = document.createElement('div')
  document.body.append(box)
  root = createRoot(box)
})
afterEach(async () => {
  await act(() => root.unmount())
  box.remove()
  vi.unstubAllGlobals()
})

const viewer = () =>
  document.querySelector<HTMLElement>('[data-image-viewer-root]')
const shown = () => viewer()?.querySelector('img')?.getAttribute('src')
const press = (label: string) =>
  act(async () =>
    document.querySelector<HTMLElement>(`[aria-label="${label}"]`)?.click(),
  )
const key = (name: string) =>
  act(
    async () =>
      void viewer()?.dispatchEvent(
        new KeyboardEvent('keydown', { key: name, bubbles: true }),
      ),
  )

async function saveCurrent() {
  await act(async () => {
    viewer()
      ?.querySelector('img')
      ?.dispatchEvent(
        new MouseEvent('contextmenu', {
          bubbles: true,
          cancelable: true,
          clientX: 10,
          clientY: 20,
        }),
      )
  })
  const save = [
    ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
  ].find((row) => row.textContent === 'Save image')
  expect(save).toBeDefined()
  await act(async () => save?.click())
}

async function open(attachments: Attachment[], first: string) {
  await act(() =>
    root.render(
      attachments.map((one) => (
        <AttachmentChip
          key={one.id}
          attachment={one}
          among={attachments}
          sessionId="s"
        />
      )),
    ),
  )
  await press(`View ${first}`)
}

describe('the pictures of a message', () => {
  const notes: Attachment = {
    id: 'notes',
    name: 'notes.txt',
    type: 'text/plain',
    size: 1,
  }

  it('keeps the arrows inside the sent message that was opened', async () => {
    await act(() =>
      root.render(
        <>
          <SentPictures pictures={[picture('a'), picture('b')]} aboveText />
          <SentPictures pictures={[picture('c'), picture('d')]} aboveText />
        </>,
      ),
    )
    await press('Preview b.png')
    expect(shown()).toContain('base64,b')
    await key('ArrowRight')
    expect(shown()).toContain('base64,a')
    await key('ArrowLeft')
    expect(shown()).toContain('base64,b')
    expect(viewer()?.textContent).toContain('(2/2)')
    expect(viewer()?.querySelector('[aria-label="Draw on image"]')).toBeNull()
  })

  it('starts at the one that was clicked, and goes round', async () => {
    await open([picture('a'), notes, picture('b'), picture('c')], 'b.png')
    expect(shown()).toContain('base64,b')
    expect(viewer()?.textContent).toContain('b.png (2/3)')
    await press('Next picture')
    expect(shown()).toContain('base64,c')
    await key('ArrowRight')
    expect(shown()).toContain('base64,a')
    await key('ArrowLeft')
    await press('Previous picture')
    expect(shown()).toContain('base64,b')
    await press('Close')
    await press('View a.png')
    expect(viewer()?.textContent).toContain('a.png (1/3)')
  })

  it('fetches one that isn’t here yet, and says when it can’t', async () => {
    const stored = { dataUrl: undefined, attachmentId: 'x' }
    let arrive: (stored: { dataUrl: string }) => void = () => {}
    // The chip asks for its thumbnail, the viewer for the picture.
    loadAttachment.mockImplementation(
      () => new Promise((resolve) => (arrive = resolve)),
    )
    await open([picture('a'), picture('b', stored)], 'a.png')
    await press('Next picture')
    expect(viewer()?.textContent).toContain('Loading image')
    await act(async () => arrive({ dataUrl: 'data:image/png;base64,late' }))
    expect(shown()).toContain('base64,late')
    await press('Previous picture')
    loadAttachment.mockRejectedValue(new Error('gone'))
    await press('Next picture')
    expect(viewer()?.textContent).toContain('could not load the picture: gone')
  })

  it('downloads the one that is shown', async () => {
    const file = new File(['new'], 'b.png', { type: 'image/png' })
    vi.stubGlobal(
      'URL',
      Object.assign(URL, {
        createObjectURL: () => 'blob:b',
        revokeObjectURL: () => {},
      }),
    )
    await open(
      [
        picture('a', { dataUrl: `data:image/png;base64,${btoa('old')}` }),
        picture('b', { dataUrl: undefined, file }),
      ],
      'a.png',
    )
    await saveCurrent()
    const [blob, name] = saveBlob.mock.calls[0]
    expect([await blob.text(), blob.type, name]).toEqual([
      'old',
      'image/png',
      'a.png',
    ])
    await press('Next picture')
    await saveCurrent()
    expect(saveBlob).toHaveBeenLastCalledWith(file, 'b.png')
  })

  it('has no arrows for a single one', async () => {
    await open([picture('a'), notes], 'a.png')
    expect(viewer()).not.toBeNull()
    expect(document.querySelector('[aria-label="Next picture"]')).toBeNull()
    expect(viewer()?.textContent).not.toContain('(1/1)')
  })
})
