// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from 'vitest'
import { copyHtmlToClipboard, copyTextToClipboard } from './clipboard'

afterEach(() => {
  vi.unstubAllGlobals()
})

/** Minimal document standing in for exactly the DOM the fallback touches. */
function fakeDocument(copySucceeds: boolean) {
  const execCommand = vi.fn(() => copySucceeds)
  const doc: { activeElement: unknown } & Record<string, unknown> = {
    activeElement: null,
    body: { appendChild: vi.fn() },
    execCommand,
  }
  const textarea = {
    value: '',
    setAttribute: vi.fn(),
    style: {} as Record<string, string>,
    // A real select() focuses the textarea.
    select: vi.fn(() => {
      doc.activeElement = textarea
    }),
    remove: vi.fn(),
  }
  doc.createElement = vi.fn(() => textarea)
  return { doc, execCommand, textarea }
}

describe('copyTextToClipboard', () => {
  it('uses navigator.clipboard when available', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined)
    vi.stubGlobal('navigator', { clipboard: { writeText } })
    await expect(copyTextToClipboard('hello')).resolves.toBe(true)
    expect(writeText).toHaveBeenCalledWith('hello')
  })

  it('falls back to execCommand when the async API is missing (insecure origin)', async () => {
    vi.stubGlobal('navigator', {})
    const { doc, execCommand, textarea } = fakeDocument(true)
    vi.stubGlobal('document', doc)
    await expect(copyTextToClipboard('over lan')).resolves.toBe(true)
    expect(execCommand).toHaveBeenCalledWith('copy')
    expect(textarea.value).toBe('over lan')
    expect(textarea.remove).toHaveBeenCalled()
  })

  it('falls back when the async API rejects (permissions)', async () => {
    const writeText = vi.fn().mockRejectedValue(new Error('denied'))
    vi.stubGlobal('navigator', { clipboard: { writeText } })
    const { doc, execCommand } = fakeDocument(true)
    vi.stubGlobal('document', doc)
    await expect(copyTextToClipboard('x')).resolves.toBe(true)
    expect(execCommand).toHaveBeenCalledWith('copy')
  })

  it('fails honestly when a focus trap steals the selection', async () => {
    vi.stubGlobal('navigator', {})
    const { doc, execCommand, textarea } = fakeDocument(true)
    textarea.select = vi.fn()
    vi.stubGlobal('document', doc)
    await expect(copyTextToClipboard('x')).resolves.toBe(false)
    expect(execCommand).not.toHaveBeenCalled()
    expect(textarea.remove).toHaveBeenCalled()
  })

  it('returns false when both strategies fail', async () => {
    vi.stubGlobal('navigator', {})
    const { doc } = fakeDocument(false)
    vi.stubGlobal('document', doc)
    await expect(copyTextToClipboard('x')).resolves.toBe(false)
  })

  it('returns false with no navigator and no document at all', async () => {
    vi.stubGlobal('navigator', undefined)
    vi.stubGlobal('document', undefined)
    await expect(copyTextToClipboard('x')).resolves.toBe(false)
  })
})

describe('copyHtmlToClipboard', () => {
  const HTML = '<b>hi</b>'

  /** A browser's own copy: it asks the page what to put on the clipboard. */
  function browserCopy(succeeds = true) {
    const flavors = new Map<string, string>()
    const execCommand = vi.fn(() => {
      if (!document.getSelection()?.toString()) return false
      const event = new Event('copy', { bubbles: true, cancelable: true })
      Object.defineProperty(event, 'clipboardData', {
        value: {
          setData: (type: string, data: string) => flavors.set(type, data),
        },
      })
      document.body.dispatchEvent(event)
      return succeeds
    })
    Object.assign(document, { execCommand })
    return flavors
  }

  afterEach(() => {
    Reflect.deleteProperty(document, 'execCommand')
    document.body.replaceChildren()
  })

  it('writes both flavors where the browser has a clipboard', async () => {
    const write = vi.fn().mockResolvedValue(undefined)
    vi.stubGlobal('navigator', { clipboard: { write } })
    const made = vi.fn()
    vi.stubGlobal(
      'ClipboardItem',
      class {
        constructor(data: Record<string, Blob>) {
          made(Object.keys(data))
        }
      },
    )
    await expect(copyHtmlToClipboard(HTML, 'hi')).resolves.toBe(true)
    expect(made).toHaveBeenCalledWith(['text/html', 'text/plain'])
    expect(write).toHaveBeenCalledTimes(1)
  })

  it('answers the browser copy on an insecure origin, and leaves focus and selection', async () => {
    vi.stubGlobal('navigator', {})
    const flavors = browserCopy()
    document.body.innerHTML = '<button>menu</button><p>selected before</p>'
    const button = document.querySelector('button')
    button?.focus()
    const text = document.querySelector('p')
    if (text) document.getSelection()?.selectAllChildren(text)

    await expect(copyHtmlToClipboard(HTML, 'hi')).resolves.toBe(true)
    expect(flavors.get('text/html')).toBe(`<meta charset="utf-8">${HTML}`)
    expect(flavors.get('text/plain')).toBe('hi')
    expect(document.activeElement).toBe(button)
    expect(document.getSelection()?.toString()).toBe('selected before')
    expect(document.body.children).toHaveLength(2)
  })

  it('falls back when the clipboard refuses, and fails honestly after that', async () => {
    const write = vi.fn().mockRejectedValue(new Error('denied'))
    vi.stubGlobal('navigator', { clipboard: { write } })
    vi.stubGlobal('ClipboardItem', class {})
    expect(browserCopy().size).toBe(0)
    await expect(copyHtmlToClipboard(HTML, 'hi')).resolves.toBe(true)
    browserCopy(false)
    await expect(copyHtmlToClipboard(HTML, 'hi')).resolves.toBe(false)
  })
})
