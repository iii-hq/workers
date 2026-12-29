import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const said = vi.hoisted(() => ({
  announce: vi.fn(),
  add: vi.fn(),
  close: vi.fn(),
}))
vi.mock('@/lib/announce', () => ({ announce: said.announce }))
vi.mock('@/components/ui/Toast', async () => ({
  ...(await vi.importActual<object>('@/components/ui/toast-helpers')),
  toastManager: { add: said.add, close: said.close },
}))

import { copyTextToClipboard } from './clipboard'

beforeEach(() => {
  for (const mock of Object.values(said)) mock.mockReset()
})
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

describe('how a copy went', () => {
  const browser = (allows: boolean) => {
    const writeText = allows
      ? vi.fn().mockResolvedValue(undefined)
      : vi.fn().mockRejectedValue(new Error('denied'))
    vi.stubGlobal('navigator', { clipboard: { writeText } })
    vi.stubGlobal('document', fakeDocument(false).doc)
  }

  it('says a failure in the corner, each time as the same message', async () => {
    browser(false)
    await copyTextToClipboard('one')
    await copyTextToClipboard('two')
    expect(said.add).toHaveBeenCalledTimes(2)
    for (const [message] of said.add.mock.calls)
      expect(message).toMatchObject({
        id: 'copy-failed',
        type: 'error',
        title: "Couldn't copy",
        data: { hideCopyButton: true },
      })
    expect(said.announce).not.toHaveBeenCalled()
  })

  it('tells a screen reader of one that worked, and takes the failure away', async () => {
    browser(true)
    await copyTextToClipboard('one')
    expect(said.announce).toHaveBeenCalledWith('Copied')
    expect(said.close).toHaveBeenCalledWith('copy-failed')
    expect(said.add).not.toHaveBeenCalled()
  })

  it('leaves to a place what it shows or speaks itself', async () => {
    const heard = () => said.announce.mock.calls.map(([text]) => text)
    browser(false)
    await copyTextToClipboard('x', { showsFailure: true })
    expect(heard()).toEqual(["Couldn't copy"])
    await copyTextToClipboard('x', { showsFailure: true, speaks: true })
    expect(heard()).toHaveLength(1)
    expect(said.add).not.toHaveBeenCalled()
    await copyTextToClipboard('x', { speaks: true })
    expect(said.add).toHaveBeenCalledTimes(1)
    browser(true)
    await copyTextToClipboard('x', { showsFailure: true, speaks: true })
    expect(heard()).toHaveLength(1)
    // What failed before is over, whoever copied now.
    expect(said.close).toHaveBeenCalledTimes(1)
  })
})
