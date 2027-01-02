// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { Activity, act, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import setup from './page'
import Page from './page-body'
import { bucketRow } from './src/useListings'

const confirmReplace = vi.hoisted(() => vi.fn())
vi.mock('./src/configuration', () => ({ StorageConfigForm: () => null }))

vi.mock('@iii-dev/console-ui', () => {
  const box = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  return {
    PageShell: box,
    PageBody: box,
    PageMain: box,
    PageSidebar: box,
    PageHeader: ({ actions }: { actions: ReactNode }) => <div>{actions}</div>,
    Button: 'button',
    EmptyState: () => null,
    Eyebrow: box,
    LiveBadge: () => null,
    Breadcrumb: () => null,
    IconButton: ({ label, onClick }: { label: string; onClick: () => void }) => (
      <button type="button" onClick={onClick}>{label}</button>
    ),
    Toolbar: ({ children, end }: { children: ReactNode; end?: ReactNode }) => (
      <div>{children}{end}</div>
    ),
    List: box,
    ListItem: ({ label, onClick }: { label: string; onClick: () => void }) => (
      <button type="button" onClick={onClick}>{label}</button>
    ),
    StatusBar: box,
    useConfirm: () => ({ dialog: null, confirm: confirmReplace }),
    Select: () => null,
    Skeleton: () => null,
    StatusDot: () => null,
    StatusPanel: ({ action }: { action: ReactNode }) => <div>{action}</div>,
    uiClasses: {},
  }
})

it('keeps the folder and selection, gating transfers until the lists return', async () => {
  const handlers = new Set<{ id: string }>()
  const on = (id: string) => {
    const entry = { id }
    handlers.add(entry)
    return () => handlers.delete(entry)
  }
  const folder = { objects: [{ key: 'docs/note', size: 3, last_modified: '2026-01-01' }], common_prefixes: [] }
  const list = vi.fn().mockResolvedValue({ objects: [], common_prefixes: [], next_cursor: 'more' })
  const more = vi.fn().mockResolvedValue(folder)
  const head = vi.fn().mockResolvedValue({ content_type: 'text/plain', size: 3, last_modified: '2026-01-01', etag: 'a' })
  const host = {
    iii: {
      browserId: 'tab',
      on,
      call: async (id: string, request: { prefix: string; cursor?: string }) => {
        if (id === 'storage::listBuckets') return { buckets: [{ name: 'photos', provider: 'local' }] }
        if (id === 'storage::listObjects') {
          if (request.cursor === 'more') return more()
          return request.prefix ? list() : { objects: [], common_prefixes: ['docs/'] }
        }
        if (id === 'storage::headObject') return head(request)
        if (id === 'storage::presignPost') return { url: '/upload', fields: {} }
        throw new Error(id)
      },
    },
  } as unknown as Host
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const render = (mode: 'visible' | 'hidden') =>
    act(async () => {
      root.render(
        <Activity mode={mode}>
          <Page host={host} />
        </Activity>,
      )
    })
  try {
    await render('visible')
    const button = (label: string) =>
      [...container.querySelectorAll('button')].find((item) => item.textContent?.trim() === label)!
    await act(async () => button('photos').click())
    await act(async () => button('docs').click())
    const upload = () => {
      const input = container.querySelector<HTMLInputElement>('input[type="file"]')!
      Object.defineProperty(input, 'files', { configurable: true, value: [new File(['abc'], 'note')] })
      input.dispatchEvent(new Event('change', { bubbles: true }))
    }
    confirmReplace.mockResolvedValueOnce(false)
    await act(async () => upload())
    expect(head).toHaveBeenCalledWith({ bucket: 'photos', key: 'docs/note' })
    expect(confirmReplace).toHaveBeenCalledWith({ title: 'Replace note?', confirmLabel: 'Replace' })
    await act(async () => button('load more').click())
    await act(async () => button('note').click())
    expect(button('delete').disabled).toBe(false)
    expect(handlers.size).toBe(2)
    await render('hidden')
    expect(handlers.size).toBe(0)
    const next = Promise.withResolvers<unknown>()
    list.mockReturnValueOnce(next.promise)
    await render('visible')
    expect(handlers.size).toBe(2)
    expect(container.querySelector('h2')?.textContent).toBe('note')
    expect(button('note')).toBeTruthy()
    expect(button('upload').disabled).toBe(true)
    expect(button('delete').disabled).toBe(true)
    more.mockRejectedValueOnce(new Error('Unavailable'))
    await act(async () => next.resolve({ objects: [], common_prefixes: [], next_cursor: 'more' }))
    expect(button('upload').disabled).toBe(true)
    expect(button('load more').disabled).toBe(false)
    await act(async () => button('load more').click())
    expect(button('note')).toBeTruthy()
    expect(button('delete').disabled).toBe(false)

    head.mockRejectedValueOnce(new Error('Unavailable'))
    await act(async () => button('Refresh folder').click())
    expect(button('download').disabled).toBe(true)
    await act(async () => button('retry metadata').click())
    expect(button('download').disabled).toBe(false)
    confirmReplace.mockResolvedValueOnce(true)
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue({ ok: true }))
    head.mockResolvedValueOnce({ content_type: 'text/plain', size: 5, last_modified: '2026-01-02', etag: 'updated' })
    await act(async () => upload())
    expect(container.querySelector('dd[title="updated"]')).toBeTruthy()
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})

it('registers the palette and settings before opening the resumable explorer', async () => {
  const register = vi.fn()
  const registerSource = vi.fn()
  const registerForm = vi.fn()
  const importModule = vi.fn().mockResolvedValue({ default: () => <div>Explorer</div> })
  setup({
    pages: { register },
    components: { PageShell: 'div', PageHeader: () => null },
    palette: { registerSource },
    configForms: { register: registerForm },
    importModule,
  } as unknown as Host)
  expect(register).toHaveBeenCalledWith(expect.objectContaining({ id: 'storage-manager', resumable: true }))
  expect(registerSource).toHaveBeenCalledWith(expect.objectContaining({ id: 'storage-objects' }))
  expect(registerForm).toHaveBeenCalledWith('storage', expect.any(Function), { layout: 'full' })
  expect(importModule).not.toHaveBeenCalled()

  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const container = document.createElement('div')
  const root = createRoot(container)
  const Explorer = register.mock.calls[0][0].render
  try {
    await act(async () => root.render(<Explorer />))
    expect(importModule).toHaveBeenCalledWith('storage/page-body.js')
    expect(container.textContent).toBe('Explorer')
  } finally {
    act(() => root.unmount())
    vi.unstubAllGlobals()
  }
})

it('uses the bucket name, label and display fields for the list', () => {
  const display = { icon: 'Box' }
  expect(bucketRow({ name: 'photos', provider: 's3', direct_downloads: false, error: 'offline', display })).toEqual({
    name: 'photos',
    label: 'S3',
    display,
  })
})
