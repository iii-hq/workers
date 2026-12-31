/**
 * Render assertions go through `renderToStaticMarkup` (no jsdom — ade/web's
 * convention), as in AttachmentChip.test.tsx.
 */

import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { LazyAttachmentState } from '@/hooks/use-lazy-attachment'
import {
  clearAttachmentCache,
  loadAttachment,
} from '@/lib/attachments/attachment-cache'
import type { AssistantMessage, Attachment } from '@/types/chat'
import { imageZoomTarget } from './image-zoom-target'
import { Message } from './Message'
import {
  MessagePicture,
  ResultPictures,
  resultPictures,
} from './MessagePicture'
import { toolPictures } from './pictures/ToolPictures'

// The real hook, its state replaced while a test sets one: a failed fetch
// can't be the first paint of a server render.
const lazyState = vi.hoisted(() => ({
  current: undefined as LazyAttachmentState | undefined,
}))
vi.mock('@/hooks/use-lazy-attachment', async (importOriginal) => {
  const actual =
    await importOriginal<typeof import('@/hooks/use-lazy-attachment')>()
  return {
    ...actual,
    useLazyAttachment: (
      ...args: Parameters<typeof actual.useLazyAttachment>
    ) => {
      const real = actual.useLazyAttachment(...args)
      return lazyState.current ? { ...real, state: lazyState.current } : real
    },
  }
})

const lazy: Attachment = {
  id: 'a_1',
  name: 'image 1',
  size: 0,
  type: 'image/png',
  attachmentId: 'a_1',
}

const inline: Attachment = {
  id: 'image-1',
  name: 'image 1',
  size: 3,
  type: 'image/png',
  dataUrl: 'data:image/png;base64,QUJD',
}

function stored(data: string) {
  return {
    attachment: {
      attachment_id: 'a_1',
      session_id: 's-1',
      name: 'image-1.png',
      mime: 'image/png',
      size: 3,
      sha256: 'deadbeef',
      created_at: 1,
    },
    data,
  }
}

describe('MessagePicture', () => {
  afterEach(() => {
    clearAttachmentCache()
    lazyState.current = undefined
  })

  it('draws a picture whose bytes came with the read, outside any control', () => {
    const html = renderToStaticMarkup(
      <MessagePicture picture={inline} sessionId="s-1" />,
    )
    expect(html).toContain('data-message-picture="ready"')
    expect(html).toContain(
      '<img src="data:image/png;base64,QUJD" alt="image 1"',
    )
    expect(html).toContain('max-h-80')
    // The transcript's viewer opens any content-sized image not in a control.
    expect(html).not.toContain('<button')
    // Focusable, with a ring, so Enter or Space opens it too.
    expect(html).toContain('tabindex="0"')
    expect(html).toContain('focus-visible:ring-3')
  })

  it('holds a box with a spinner while the bytes of an elided picture load', () => {
    const html = renderToStaticMarkup(
      <MessagePicture picture={lazy} sessionId="s-1" />,
    )
    expect(html).toContain('data-message-picture="loading"')
    expect(html).toContain('aria-busy="true"')
    expect(html).not.toContain('<img')
  })

  it('draws the cached bytes on the first paint, with no request', async () => {
    const call = vi.fn(async () => stored('REVG'))
    await loadAttachment('s-1', 'a_1', call)
    const html = renderToStaticMarkup(
      <MessagePicture picture={lazy} sessionId="s-1" />,
    )
    expect(html).toContain('<img src="data:image/png;base64,REVG"')
    expect(call).toHaveBeenCalledTimes(1)
  })

  it("says it can't load a picture with neither bytes nor an id", () => {
    const html = renderToStaticMarkup(
      <MessagePicture
        picture={{ ...lazy, attachmentId: undefined }}
        sessionId="s-1"
      />,
    )
    expect(html).toContain('data-message-picture="failed"')
    expect(html).toContain('Can&#x27;t load this image')
  })

  it('offers Retry as a design-system button while a retry is left', () => {
    lazyState.current = { phase: 'failed', reason: 'gone', retryable: true }
    const html = renderToStaticMarkup(
      <MessagePicture picture={lazy} sessionId="s-1" />,
    )
    expect(html).toContain('data-message-picture="failed"')
    // A group, so a screen reader still reaches the button inside.
    expect(html).toContain('role="group"')
    expect(html).toContain('data-slot="button"')
    expect(html).toContain('>Retry</button>')
    lazyState.current = { phase: 'failed', reason: 'gone', retryable: false }
    expect(
      renderToStaticMarkup(<MessagePicture picture={lazy} sessionId="s-1" />),
    ).not.toContain('Retry')
  })

  it('never draws nor fetches a picture of another type, an SVG say', async () => {
    const svg = 'data:image/svg+xml;base64,PHN2Zy8+'
    const call = vi.fn(async () => stored('PHN2Zy8+'))
    await loadAttachment('s-1', 'a_1', call)
    for (const picture of [
      { ...inline, type: 'image/svg+xml', dataUrl: svg },
      { ...lazy, type: 'image/svg+xml' },
    ]) {
      const html = renderToStaticMarkup(
        <MessagePicture picture={picture} sessionId="s-1" />,
      )
      expect(html).toContain('data-message-picture="failed"')
      expect(html).not.toContain('<img')
    }
  })

  it('is a picture the viewer opens', () => {
    const image = {
      tagName: 'IMG',
      src: 'data:image/png;base64,QUJD',
      alt: 'image 1',
      closest: () => null,
      getBoundingClientRect: () => ({ width: 320, height: 200 }),
    }
    expect(imageZoomTarget(image as unknown as EventTarget)).toEqual({
      src: 'data:image/png;base64,QUJD',
      alt: 'image 1',
    })
  })
})

describe('a reply with pictures', () => {
  const reply: AssistantMessage = {
    id: 'e_r:0',
    role: 'assistant',
    content: 'Here is the p95:',
    pictures: [inline],
    createdAt: 1,
  }

  it('draws its pictures under the prose', () => {
    const html = renderToStaticMarkup(<Message message={reply} />)
    const prose = html.indexOf('Here is the p95:')
    const picture = html.indexOf('data-reply-pictures')
    expect(prose).toBeGreaterThan(-1)
    expect(picture).toBeGreaterThan(prose)
  })

  it('is no "thinking…" when a segment holds only a picture', () => {
    const html = renderToStaticMarkup(
      <Message message={{ ...reply, content: '' }} />,
    )
    expect(html).toContain('data-reply-pictures')
    expect(html).not.toContain('thinking…')
  })
})

describe('resultPictures', () => {
  it("reads the image blocks of a settled call's content, in order", () => {
    const pictures = resultPictures({
      content: [
        { type: 'text', text: 'a screenshot' },
        { type: 'image', mime: 'image/png', data: '', attachment_id: 'a_2' },
        { type: 'image', mime: 'image/jpeg', data: 'QUJD' },
      ],
      details: null,
    })
    expect(pictures).toMatchObject([
      { id: 'a_2', attachmentId: 'a_2', type: 'image/png' },
      {
        id: 'image-2',
        type: 'image/jpeg',
        dataUrl: 'data:image/jpeg;base64,QUJD',
      },
    ])
  })

  it("reads a failed call's pictures from its error, and none from another shape", () => {
    const failed = {
      error: {
        kind: 'function_error',
        message: 'the page timed out',
        content: [
          { type: 'text', text: 'the page timed out' },
          { type: 'image', mime: 'image/png', data: '', attachment_id: 'a_3' },
        ],
      },
    }
    expect(resultPictures(failed)).toMatchObject([
      { id: 'a_3', attachmentId: 'a_3', type: 'image/png' },
    ])
    expect(resultPictures({ error: { kind: 'function_error' } })).toEqual([])
    expect(resultPictures({ error: 'boom' })).toEqual([])
    expect(resultPictures('done')).toEqual([])
    expect(resultPictures(null)).toEqual([])
  })

  it('draws opened results up to 16rem', () => {
    const html = renderToStaticMarkup(
      <ResultPictures
        output={{
          content: [{ type: 'image', mime: 'image/png', data: 'QUJD' }],
        }}
        sessionId="s-1"
      />,
    )
    expect(html).toContain('data-result-pictures')
    expect(html).toContain('max-h-64')
    expect(
      renderToStaticMarkup(<ResultPictures output={{ content: [] }} />),
    ).toBe('')
  })
})

it('keeps the first copy across folded calls and skips unloaded calls', () => {
  const output = {
    content: [
      { type: 'image', mime: 'image/png', data: 'QUJD' },
      { type: 'image', attachment_id: 'stored' },
    ],
  }
  const call = {
    role: 'function-call' as const,
    id: 'one',
    functionId: 'draw',
    createdAt: 1,
    input: {},
    output,
  }
  expect(
    toolPictures([
      { ...call, id: 'pending', running: true },
      {
        ...call,
        id: 'past',
        unloaded: true,
      },
      call,
      { ...call, id: 'two' },
    ]).map(({ callId, picture }) => [callId, picture.id]),
  ).toEqual([
    ['one', 'image-1'],
    ['one', 'stored'],
  ])
})
