// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({
  Button: ({ asChild, children, onClick }: { asChild?: boolean; children?: ReactNode; onClick?: () => void }) =>
    asChild ? <>{children}</> : <button type="button" onClick={onClick}>{children}</button>,
}))

import { PdfPreview, pdfWay } from '../PdfPreview'
import { readPdfText } from '../pdf-text'
import type { PreviewState } from '../preview-state'

const CHROME = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/149.0.0.0 Safari/537.36'
const FIREFOX = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:151.0) Gecko/20100101 Firefox/151.0'
const SAFARI = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.5 Safari/605.1.15'
const PHONES = [
  // Chrome and Firefox on an iPhone are WebKit too.
  'Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/149.0.0.0 Mobile/15E148 Safari/604.1',
  'Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/151.0 Mobile/15E148 Safari/605.1.15',
]

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
const hostOf = (answers: Record<string, unknown>) => {
  const call = vi.fn(async (id: string, _input: Record<string, unknown>) => {
    // As the engine says it.
    const answer = answers[id] ?? new Error(`Function ${id} not found`)
    if (answer instanceof Error) throw answer
    return answer
  })
  return { host: { iii: { call } } as unknown as Host, call }
}
const body = (text: string, truncated = false) => ({ body: { text, truncated } })
const file = new Blob(['%PDF-1.7'], { type: 'application/pdf' })

let close = () => {}
afterEach(() => {
  close()
  vi.restoreAllMocks()
})
async function show(browser: { userAgent: string; pdfViewerEnabled: boolean }, host: Host, state: PreviewState = {}) {
  vi.stubGlobal('navigator', browser)
  const page = document.createElement('div')
  const root = createRoot(page)
  close = () => act(() => root.unmount())
  await act(async () => root.render(<PdfPreview host={host} url="blob:x" blob={file} name="a/report.pdf" state={state} />))
  await act(() => new Promise<void>((done) => setTimeout(done, 20)))
  return { page }
}

describe('a PDF in the editor', () => {
  it('is shown the way this browser can', () => {
    const way = (userAgent: string, pdfViewerEnabled = true) => pdfWay({ userAgent, pdfViewerEnabled })
    expect(way(FIREFOX)).toBe('sandboxed')
    for (const userAgent of [CHROME, `${CHROME} Edg/149.0.0.0`]) expect(way(userAgent)).toBe('asks')
    for (const userAgent of [SAFARI, ...PHONES, 'Somebody/1.0']) expect(way(userAgent)).toBe('elsewhere')
    for (const userAgent of [FIREFOX, CHROME, SAFARI]) expect(way(userAgent, false)).toBe('elsewhere')
  })

  it('stands in a sandbox that keeps boxes and printing away where the browser draws it there, and asks no worker', async () => {
    const { host, call } = hostOf({ 'pdf::extract-text': body('text') })
    const { page } = await show({ userAgent: FIREFOX, pdfViewerEnabled: true }, host)
    const frame = page.querySelector('iframe')
    expect([frame?.getAttribute('src'), frame?.getAttribute('sandbox')]).toEqual(['blob:x', 'allow-scripts'])
    expect(page.querySelector('embed, object')).toBeNull()
    expect(call).not.toHaveBeenCalled()
  })

  it('waits for a click where no sandbox can hold it, each time it is opened', async () => {
    const state: PreviewState = {}
    for (let time = 0; time < 2; time++) {
      const { page } = await show({ userAgent: CHROME, pdfViewerEnabled: true }, hostOf({}).host, state)
      expect(page.querySelector('iframe')).toBeNull()
      act(() => page.querySelector('button')?.click())
      const frame = page.querySelector('iframe')
      expect([frame?.getAttribute('src'), frame?.hasAttribute('sandbox')]).toEqual(['blob:x', false])
      close()
    }
  })

  it('has a way to open it and its text where it is not drawn, read once for the tab', async () => {
    const { host, call } = hostOf({ 'pdf::extract-text': body('Apples: 120 kilos', true) })
    const state: PreviewState = {}
    const { page } = await show({ userAgent: SAFARI, pdfViewerEnabled: true }, host, state)
    const link = page.querySelector('a')
    expect([link?.getAttribute('href'), link?.target, link?.rel]).toEqual(['blob:x', '_blank', 'noopener'])
    expect(page.querySelector('pre')?.textContent).toBe('Apples: 120 kilos')
    expect(page.textContent).toContain('The first part of its text')
    expect(page.querySelector('iframe')).toBeNull()
    close()
    const again = await show({ userAgent: SAFARI, pdfViewerEnabled: true }, host, state)
    expect(again.page.querySelector('pre')?.textContent).toBe('Apples: 120 kilos')
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('says what it can tell when there is no text', async () => {
    const said = async (answer: unknown) => {
      const { page } = await show({ userAgent: SAFARI, pdfViewerEnabled: true }, hostOf(answer === null ? {} : { 'pdf::extract-text': answer }).host)
      const text = page.textContent ?? ''
      close()
      return text.replace('This browser does not show a PDF inside the IDE.Open in a new tab', '')
    }
    expect(await said(null)).toBe('Its text can stand here when the pdf or the document worker runs.Try again')
    expect(await said(body(' \n'))).toContain('It may be a scan')
    expect(await said(new Error('text extraction failed: the document is encrypted and this function cannot decrypt'))).toContain('locked with a password')
    expect(await said(new Error('text extraction failed: invalid xref'))).toBe('Its text could not be read.Try again')
  })

  it('tries again after a failure, by a button and when its tab comes back, but not when the answer stays the same', async () => {
    const answers: Record<string, unknown> = {}
    const { host, call } = hostOf(answers)
    const browser = { userAgent: SAFARI, pdfViewerEnabled: true }
    const state: PreviewState = {}
    await show(browser, host, state)
    close()
    answers['pdf::extract-text'] = new Error('timed out')
    const { page } = await show(browser, host, state)
    expect(page.textContent).toContain('could not be read')
    answers['pdf::extract-text'] = body(' ')
    await act(async () => page.querySelector('button')?.click())
    await act(() => new Promise<void>((done) => setTimeout(done, 20)))
    expect(page.textContent).toContain('It may be a scan')
    expect(page.querySelector('button')).toBeNull()
    close()
    call.mockClear()
    await show(browser, host, state)
    expect(call).not.toHaveBeenCalled()
  })
})

describe('readPdfText', () => {
  it('asks the document worker when the PDF worker is not there', async () => {
    const { host, call } = hostOf({ 'document::to-markdown': body('# Report\n\n## Apples\n#1 of 3') })
    expect(await readPdfText(host, file)).toEqual({ kind: 'text', text: 'Report\n\nApples\n#1 of 3', cut: false })
    expect(call.mock.calls.map(([id]) => id)).toEqual(['pdf::extract-text', 'document::to-markdown'])
  })

  it('sends the bytes, and no path or name of the file', async () => {
    const { host, call } = hostOf({ 'document::to-markdown': body('x') })
    await readPdfText(host, file)
    expect(call.mock.calls.map(([, input]) => input)).toEqual([
      { bytes_base64: btoa('%PDF-1.7'), max_chars: 100_000 },
      { bytes_base64: btoa('%PDF-1.7'), max_chars: 100_000, file_name: 'file.pdf' },
    ])
  })

  it('does not try another worker after a real failure, and sends nothing too large', async () => {
    const { host, call } = hostOf({ 'pdf::extract-text': new Error('timed out'), 'document::to-markdown': body('x') })
    expect(await readPdfText(host, file)).toEqual({ kind: 'failed' })
    expect(call).toHaveBeenCalledTimes(1)
    expect(await readPdfText(host, { size: 33 * 1024 * 1024 } as Blob)).toEqual({ kind: 'large' })
    expect(call).toHaveBeenCalledTimes(1)
  })
})
