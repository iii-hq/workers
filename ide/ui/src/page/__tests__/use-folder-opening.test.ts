import type { Host } from '@iii-dev/console-ui'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { FlatTree } from '../coder'
import { useFolderOpening } from '../use-folder-opening'
import { mount } from './bare-hooks'

vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  ...(await import('./bare-hooks')).hooks,
}))

/** The worker's answers, given when the test says so. */
const { asked } = vi.hoisted(() => ({
  asked: new Map<string, { found: (path?: string) => void; failed: (code: string, message: string) => void }>(),
}))
vi.mock('../coder', async (original) => ({
  ...(await original<typeof import('../coder')>()),
  workspaceValidate: (_host: Host, path: string) =>
    new Promise((resolve, reject) => {
      asked.set(path, {
        found: (real = path) => resolve({ path: real }),
        // As the worker's errors arrive.
        failed: (code, message) => reject(new Error(`handler error: ${JSON.stringify({ code, message })}`)),
      })
    }),
}))

const listing = () => ({ kinds: new Map() }) as unknown as FlatTree
const did: string[] = []
const page = {
  host: {} as Host,
  root: '/repo' as string | null,
  tree: listing() as FlatTree | null,
  showHidden: true,
  setShowHidden: (show: boolean) => void did.push(`hidden ${show}`),
  reveal: (rel: string) => void did.push(`reveal ${rel}`),
  changeRoot: (path: string, _onFailed: (error: unknown) => void) => void did.push(`root ${path}`),
  openFile: (path: string) => void did.push(`file ${path}`),
  showNotice: () => void did.push('notice'),
}
const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

beforeEach(() => {
  did.length = 0
  asked.clear()
})

describe('useFolderOpening', () => {
  it('unfolds, browses, opens a file or says why not', async () => {
    const view = mount(useFolderOpening, page)
    for (const path of ['/repo/src', '/other', '/repo/run', '/repo/gone']) view.result.open(path)
    // Only the last one asked for counts.
    asked.get('/repo/src')?.found()
    asked.get('/repo/gone')?.failed('S211', '/repo/S212/gone: not found')
    await settle()
    expect(did).toEqual(['notice'])
    expect(view.result.notice).toBe('/repo/gone: It is not there, or the IDE may not read it.')
    did.length = 0

    view.result.open('/repo/src')
    expect(view.result.notice).toBeNull()
    asked.get('/repo/src')?.found()
    await settle()
    view.result.open('/other')
    asked.get('/other')?.found('/private/other')
    await settle()
    view.result.open('/repo/run')
    asked.get('/repo/run')?.failed('S212', 'not a directory')
    await settle()
    expect(did).toEqual(['reveal src', 'root /private/other', 'file /repo/run'])
  })

  it('says so when the other folder is gone by the time it is browsed', async () => {
    const fail: ((error: unknown) => void)[] = []
    const view = mount(useFolderOpening, { ...page, changeRoot: (_path, onFailed) => void fail.push(onFailed) })
    const browse = async () => {
      view.result.open('/other')
      asked.get('/other')?.found()
      await settle()
    }
    await browse()
    fail[0](new Error('the worker is away'))
    await settle()
    expect(view.result.notice).toBe('/other: the worker is away')
    expect(did).toEqual(['notice'])
    // One that something newer took the place of stays silent.
    await browse()
    view.result.forget()
    fail[1](new Error('the worker is away'))
    await settle()
    expect(view.result.notice).toBeNull()
  })

  it('forgets a folder when something newer is asked for', async () => {
    const view = mount(useFolderOpening, page)
    view.result.open('/other')
    view.result.forget()
    asked.get('/other')?.found()
    await settle()
    expect(did).toEqual([])
  })

  it('uses the page as it is when the answer comes', async () => {
    const view = mount(useFolderOpening, page)
    view.result.open('/other/pkg')
    view.rerender({ ...page, root: '/other', reveal: (rel) => void did.push(`now ${rel}`) })
    asked.get('/other/pkg')?.found()
    await settle()
    expect(did).toEqual(['now pkg'])
  })

  it('shows hidden files first, and waits for the tree listed with them', async () => {
    const hiding = { ...page, showHidden: false }
    const view = mount(useFolderOpening, hiding)
    view.result.open('/repo/.github')
    asked.get('/repo/.github')?.found()
    await settle()
    expect(did).toEqual(['hidden true'])
    view.rerender({ ...hiding, showHidden: true })
    view.rerender({ ...hiding, showHidden: true, tree: null })
    expect(did).toEqual(['hidden true'])
    view.rerender({ ...hiding, showHidden: true, tree: listing() })
    expect(did).toEqual(['hidden true', 'reveal .github'])
  })

  it('leaves a waiting dotfolder when a file is opened meanwhile', async () => {
    const hiding = { ...page, showHidden: false }
    const view = mount(useFolderOpening, hiding)
    view.result.open('/repo/.github')
    asked.get('/repo/.github')?.found()
    await settle()
    view.result.forget()
    view.rerender({ ...hiding, showHidden: true, tree: listing() })
    expect(did).toEqual(['hidden true'])
  })

  it('stays in a folder the page went to while the dotfolder waited', async () => {
    const hiding = { ...page, showHidden: false }
    const view = mount(useFolderOpening, hiding)
    view.result.open('/repo/.github')
    asked.get('/repo/.github')?.found()
    await settle()
    view.rerender({ ...hiding, showHidden: true, root: '/other', tree: listing() })
    expect(did).toEqual(['hidden true'])
  })
})
