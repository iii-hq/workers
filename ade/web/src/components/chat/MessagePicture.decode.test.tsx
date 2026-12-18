// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Attachment } from '@/types/chat'
import { MessagePicture } from './MessagePicture'

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

// A PNG signature and nothing else: a data URL the browser can't decode.
const cut: Attachment = {
  id: 'image-1',
  name: 'image 1',
  size: 8,
  type: 'image/png',
  dataUrl: 'data:image/png;base64,iVBORw0KGgo=',
}

describe('a picture the browser cannot decode', () => {
  it("says it can't load it, with no Retry, and tries a new source again", async () => {
    await act(async () => root.render(<MessagePicture picture={cut} />))
    const image = host.querySelector('img')
    expect(image?.hasAttribute('data-image-zoom')).toBe(true)
    await act(async () => {
      image?.dispatchEvent(new Event('error'))
    })
    const figure = host.querySelector('figure')
    expect(figure?.getAttribute('data-message-picture')).toBe('failed')
    expect(host.textContent).toContain("Can't load this image")
    expect(host.querySelector('button')).toBeNull()
    expect(host.querySelector('img')).toBeNull()

    const other = { ...cut, dataUrl: 'data:image/png;base64,QUJD' }
    await act(async () => root.render(<MessagePicture picture={other} />))
    expect(host.querySelector('img')?.getAttribute('src')).toBe(other.dataUrl)
  })
})
