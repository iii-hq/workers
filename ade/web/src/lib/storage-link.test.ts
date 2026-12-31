// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { getIiiClient } from '@/lib/iii-client'
import {
  resetPanelContextForTests,
  subscribePanelOpen,
} from '@/lib/panel-context'
import {
  isStorageFolder,
  openStorageLink,
  parseStorageLink,
  STORAGE_PAGE_ID,
  storageLinkFolder,
} from '@/lib/storage-link'
import { registerExtPage, setWorkerPagesOff } from '@/lib/ui-slots'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const call = vi.fn()
const opened = vi.fn()
let removePage: (() => void) | null = null

function withStoragePage() {
  removePage = registerExtPage({
    id: STORAGE_PAGE_ID,
    title: 'storage',
    scope: 'storage',
    path: 'storage/page.js',
    render: () => null,
  })
}

/** The storage worker's error as the browser SDK rejects with it. */
function storageError(body: Record<string, unknown>) {
  return {
    code: 'invocation_failed',
    message: `handler error: ${JSON.stringify(body)}`,
  }
}

beforeEach(() => {
  resetPanelContextForTests()
  call.mockReset()
  opened.mockReset()
  subscribePanelOpen(opened)
  vi.mocked(getIiiClient).mockResolvedValue({ call } as never)
})

afterEach(() => {
  removePage?.()
  removePage = null
  setWorkerPagesOff(false)
  resetPanelContextForTests()
  vi.restoreAllMocks()
})

describe('parseStorageLink', () => {
  it('reads the bucket and the decoded key', () => {
    expect(
      parseStorageLink('iii://storage/acme-reports/q4/summary.pdf'),
    ).toEqual({ bucket: 'acme-reports', key: 'q4/summary.pdf' })
    expect(
      parseStorageLink(
        'iii://storage/acme-reports/q4%20drafts/r%C3%A9sum%C3%A9%20%232%3F.md',
      ),
    ).toEqual({ bucket: 'acme-reports', key: 'q4 drafts/résumé #2?.md' })
    expect(parseStorageLink('III://storage/my%20bucket/a+b')).toEqual({
      bucket: 'my bucket',
      key: 'a+b',
    })
    // The storage worker writes a final dot as %2E.
    expect(parseStorageLink('iii://storage/b/notes%2E')).toEqual({
      bucket: 'b',
      key: 'notes.',
    })
  })

  it('refuses a raw ? or #, which the storage worker writes encoded', () => {
    // `a?b.txt` is `a%3Fb.txt`: cutting at `?` would open `a` instead.
    for (const url of [
      'iii://storage/b/a?b.txt',
      'iii://storage/b/k.txt?x=1',
      'iii://storage/b/notes#2.md',
      'iii://storage/b?x=1',
      'iii://storage#top/b/k',
    ]) {
      expect(parseStorageLink(url), url).toBeNull()
    }
    expect(parseStorageLink('iii://storage/b/a%3Fb%23c.txt')).toEqual({
      bucket: 'b',
      key: 'a?b#c.txt',
    })
  })

  it('reads a bucket root and a folder', () => {
    const root = parseStorageLink('iii://storage/acme-reports')
    expect(root).toEqual({ bucket: 'acme-reports', key: '' })
    const folder = parseStorageLink('iii://storage/acme-reports/q4/')
    expect(folder).toEqual({ bucket: 'acme-reports', key: 'q4/' })
    expect(root && isStorageFolder(root)).toBe(true)
    expect(folder && storageLinkFolder(folder)).toBe('q4/')
    const file = parseStorageLink('iii://storage/b/q4/drafts/a.md')
    expect(file && isStorageFolder(file)).toBe(false)
    expect(file && storageLinkFolder(file)).toBe('q4/drafts/')
  })

  it.each([
    'https://example.com/a',
    'iii://kanban/KAN-1',
    'iii://storage',
    'iii://storage/',
    'iii://storagex/b/k',
    'iii://storage/./k',
    'iii://storage/../k',
    'iii://storage/a%2Fb/k',
    'iii://storage/b/a//c',
    'iii://storage/b/./c',
    'iii://storage/b/a/..',
    'iii://storage/b/%ZZ',
    'iii://storage/b/%C3',
    'iii://storage/b/a%0Ab',
    'storage/b/k',
  ])('names nothing for %s', (url) => {
    expect(parseStorageLink(url)).toBeNull()
  })
})

describe('openStorageLink', () => {
  it('opens the Storage page at the object once it is there', async () => {
    withStoragePage()
    call.mockResolvedValue({ size: 3 })
    await openStorageLink({ bucket: 'acme-reports', key: 'q4/summary.pdf' })
    expect(call).toHaveBeenCalledWith('storage::headObject', {
      bucket: 'acme-reports',
      key: 'q4/summary.pdf',
    })
    expect(opened).toHaveBeenCalledWith(
      expect.objectContaining({
        pageId: STORAGE_PAGE_ID,
        context: {
          bucket: 'acme-reports',
          prefix: 'q4/',
          objectKey: 'q4/summary.pdf',
        },
      }),
    )
  })

  it('opens a folder on the Storage page after listing it', async () => {
    withStoragePage()
    call.mockResolvedValue({ objects: [], common_prefixes: [] })
    await openStorageLink({ bucket: 'acme-reports', key: 'q4/' })
    expect(call).toHaveBeenCalledWith('storage::listObjects', {
      bucket: 'acme-reports',
      prefix: 'q4/',
      delimiter: '/',
      limit: 1,
    })
    expect(opened).toHaveBeenCalledWith(
      expect.objectContaining({
        context: { bucket: 'acme-reports', prefix: 'q4/' },
      }),
    )
  })

  it('says why when the object is gone, and opens nothing', async () => {
    withStoragePage()
    call.mockRejectedValue(
      storageError({ code: 'OBJECT_NOT_FOUND', bucket: 'b', key: 'gone.txt' }),
    )
    await expect(
      openStorageLink({ bucket: 'b', key: 'gone.txt' }),
    ).rejects.toThrow('b/gone.txt is not in storage: it was moved or deleted.')
    expect(opened).not.toHaveBeenCalled()
  })

  it('says why when the bucket is unknown', async () => {
    withStoragePage()
    call.mockRejectedValue(
      storageError({ code: 'UNKNOWN_BUCKET', bucket: 'nope' }),
    )
    await expect(openStorageLink({ bucket: 'nope', key: 'k' })).rejects.toThrow(
      "This engine's storage has no bucket named nope.",
    )
  })

  it('without the Storage page, opens a presigned link in a new tab', async () => {
    const tab = { opener: {}, location: { href: '' }, close: vi.fn() }
    const open = vi
      .spyOn(window, 'open')
      .mockReturnValue(tab as unknown as Window)
    call.mockResolvedValue({ url: 'https://r2.example/acme/q4.pdf?sig=1' })
    const pending = openStorageLink({ bucket: 'acme', key: 'q4.pdf' })
    // The tab opens within the click, before anything is awaited.
    expect(open).toHaveBeenCalledWith('', '_blank')
    await pending
    expect(call).toHaveBeenCalledWith('storage::presignUrl', {
      bucket: 'acme',
      key: 'q4.pdf',
      method: 'GET',
      expires_in_seconds: 600,
    })
    expect(tab.opener).toBeNull()
    expect(tab.location.href).toBe('https://r2.example/acme/q4.pdf?sig=1')
    expect(opened).not.toHaveBeenCalled()
  })

  it('says when the browser blocks the new tab, and asks nothing', async () => {
    vi.spyOn(window, 'open').mockReturnValue(null)
    await expect(
      openStorageLink({ bucket: 'acme', key: 'q4.pdf' }),
    ).rejects.toThrow(
      'The browser blocked the new tab for acme/q4.pdf. Allow pop-ups for this page, then click the link again.',
    )
    expect(call).not.toHaveBeenCalled()
  })

  it('without the storage worker, closes the tab and says so', async () => {
    const tab = { opener: {}, location: { href: '' }, close: vi.fn() }
    vi.spyOn(window, 'open').mockReturnValue(tab as unknown as Window)
    call.mockRejectedValue({
      code: 'function_not_found',
      message: 'function storage::presignUrl not found',
    })
    await expect(
      openStorageLink({ bucket: 'acme', key: 'q4.pdf' }),
    ).rejects.toThrow(
      'Storage is not available. Enable or reconnect the storage worker, then click this link again.',
    )
    expect(tab.close).toHaveBeenCalled()
  })

  it('without the Storage page, a folder says what is missing', async () => {
    const open = vi.spyOn(window, 'open')
    await expect(
      openStorageLink({ bucket: 'acme', key: 'q4/' }),
    ).rejects.toThrow(
      'acme/q4/ is a folder, and the Storage page is not available. Enable or reconnect the storage worker',
    )
    setWorkerPagesOff(true)
    await expect(
      openStorageLink({ bucket: 'acme', key: 'q4/' }),
    ).rejects.toThrow(
      'the Storage page is not available. Worker pages are off on this engine.',
    )
    expect(open).not.toHaveBeenCalled()
    expect(call).not.toHaveBeenCalled()
  })
})
