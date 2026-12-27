/**
 * Render assertions go through `renderToStaticMarkup` (no jsdom — ade/web's
 * convention), as in MessagePicture.test.tsx.
 */

import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { AppPictureState } from '@/lib/app-pictures'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { FunctionCallMessage } from '@/types/chat'
import { AppPicture, resultText } from './AppPicture'

const shown = vi.hoisted(() => ({
  state: { phase: 'none' } as AppPictureState,
}))
vi.mock('@/lib/app-pictures', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/app-pictures')>()),
  useAppPicture: () => shown.state,
}))
vi.mock('@/hooks/use-lazy-attachment', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/hooks/use-lazy-attachment')>()),
  useLazyAttachment: () => ({
    ref: () => {},
    request: () => {},
    state: { phase: 'ready', dataUrl: 'data:image/webp;base64,AA==' },
  }),
}))

const call = {
  id: 'm1',
  role: 'function-call',
  functionId: 'mcp::garden::beds',
  sessionId: 's1',
  resultEntryId: 'e1',
  input: {},
  output: { content: [{ type: 'text', text: 'Three <b>beds</b>' }] },
} as unknown as FunctionCallMessage

const drawn = {
  attachment_id: 'a1',
  width: 760,
  height: 300,
  cut: false,
  reduced: false,
}

function render(state: AppPictureState, text = true): string {
  setChatCapabilitiesForTests({ appPictures: true })
  shown.state = state
  return renderToStaticMarkup(<AppPicture message={call} text={text} />)
}

afterEach(() => setChatCapabilitiesForTests(null))

describe('an app under its call', () => {
  it('is an image with the console’s own label, and the result as text', () => {
    const html = render({
      phase: 'done',
      app: { server: 'garden', picture: drawn },
    })
    expect(html).toContain('Picture of an app from garden')
    expect(html).toContain('<img')
    expect(html).not.toMatch(/<(iframe|object|embed|script|a|button)\b/)
    // Plain text: what the tool said is no markup.
    expect(html).toContain('Three &lt;b&gt;beds&lt;/b&gt;')
  })

  it('says what the picture is missing', () => {
    const html = render({
      phase: 'done',
      app: {
        server: 'garden',
        picture: { ...drawn, cut: true, reduced: true },
        left_out: ['https://cdn.example.com'],
      },
    })
    expect(html).toContain('The picture ends here')
    expect(html).toContain('Drawn without data a hook changed')
    expect(html).toContain('Left out: https://cdn.example.com')
  })

  it('without a picture says why, and offers another try where it helps', () => {
    const needs = render({
      phase: 'done',
      app: {
        server: 'garden',
        reason: 'needs_internet',
        left_out: ['cdn.example.com'],
      },
    })
    expect(needs).toContain(
      'The app from garden needs something from the internet (cdn.example.com), so there is no picture',
    )
    expect(needs).not.toContain('<button')
    const slow = render({
      phase: 'done',
      app: { server: 'garden', reason: 'too_slow' },
    })
    expect(slow).toContain('took too long')
    expect(slow).toContain('Try again')
  })

  it('keeps the text to the open row, and shows nothing where nothing is known', () => {
    const app = { server: 'garden', picture: drawn }
    expect(render({ phase: 'done', app }, false)).not.toContain('Three')
    expect(render({ phase: 'none' })).not.toContain('garden')
    setChatCapabilitiesForTests({ appPictures: false })
    expect(renderToStaticMarkup(<AppPicture message={call} text />)).toBe('')
  })
})

describe('the text of a result', () => {
  it('reads text blocks only', () => {
    const image = { type: 'image', mime: 'image/png', data: 'AA' }
    expect(resultText([image, { type: 'text', text: 'one' }])).toBe('one')
    expect(resultText('plain')).toBe('plain')
    expect(resultText({ content: [image] })).toBe('')
    expect(resultText(null)).toBe('')
  })
})
