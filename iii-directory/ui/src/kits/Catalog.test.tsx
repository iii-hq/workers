// @vitest-environment jsdom
import type { Host } from '@iii-dev/console-ui'
import { act, type ReactNode, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { KitListView } from '../function-call/KitsViews'
import { KitsView, type KitsRoute } from './KitsView'

const pane = vi.hoisted(() => ({ narrow: false }))
vi.mock('@iii-dev/console-ui/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@iii-dev/console-ui/hooks')>()),
  usePaneState: (_: string, initial: unknown) => useState(initial),
  useContainerNarrow: () => pane,
}))
vi.mock('@iii-dev/console-ui', () => {
  const Null = () => null
  const childrenOnly = ({ children }: { children: ReactNode }) => <>{children}</>
  return {
    Card: childrenOnly, MetaRow: Null, Tabs: Null, TabsList: Null, TabsTrigger: Null, TabsContent: Null,
    Button: 'button', ShadcnButton: 'button', ShadcnInput: 'input', Skeleton: 'span', ShadcnSkeleton: 'span', Eyebrow: 'div',
    ShadcnKbd: 'kbd', PageSidebar: childrenOnly, ShadcnDropdownMenu: Null, ShadcnDropdownMenuTrigger: Null,
    ShadcnDropdownMenuContent: Null, ShadcnDropdownMenuGroup: Null, ShadcnDropdownMenuItem: Null,
    Tooltip: Null, TooltipContent: Null, TooltipTrigger: Null,
    ShadcnSelect: ({ children, onValueChange }: { children: ReactNode; onValueChange: (v: string) => void }) =>
      <select onChange={event => onValueChange(event.target.value)}>{children}</select>,
    ShadcnSelectTrigger: Null, ShadcnSelectValue: Null, ShadcnSelectContent: childrenOnly, ShadcnSelectItem: 'option',
    Dialog: Null, DialogContent: Null, DialogTitle: Null, DialogDescription: Null, FileDiff: Null,
    SegmentedControl: Null, useConfirm: () => ({ confirm: async () => true }),
    StatusPanel: ({ detail, action }: { detail: string; action: ReactNode }) => <div>{detail}{action}</div>,
  }
})

const id = 'tacoda/ghola'
const kit = (name = id) => ({ id: name, version: '2.0.0', author: {handle: 'tacoda', verified: true},
  tags: ['pull-requests'], description: '<b>plain</b>', counts: { agents: 1, skills: 1, workers: 1 } })
const page = (ids: string[], next?: string) => ({ kits: ids.map(kit), pagination: {has_more: !!next, next_cursor: next} })
const search = vi.fn(async (_: Record<string, string>) => page([id]))
const plan = { kind: 'install', plan_id: 'p1', kit: id, to: '1.0.0', files: [], workers: [], functions: [],
  capabilities: {}, blocking: [], warnings: ['github', 'fp'].map(worker => ({ code: 'shared_worker_downgrade',
    message: `${worker} below iii/workflow requirement` })) }
type DownloadResult = { plan: typeof plan } | { status: 'up_to_date'; kit: string }
const download = vi.fn(async (): Promise<DownloadResult> => ({ plan }))
const installed = { kit: 'iii/workflow', version: '1', files: {}, workers: {} }
const day = 24 * 60 * 60 * 1000
const listKits = vi.fn(async () => ({
  kits: [installed],
  pending: download.mock.calls.length ? [{
    ...plan, counts: {}, warnings: 2, blocking: false, expires_at: new Date(Date.now() + day).toISOString(),
  }] : [],
}))
const call = vi.fn(async (fn: string, payload: Record<string,string>) => {
  switch (fn) {
    case 'directory::kits::get': return {kit: payload.kit, version: '1', files: {}, workers: {}, file_list: [], worker_status: []}
    case 'directory::kits::apply': return {status: 'replanned', plan, message: 'Replanned'}
    case 'directory::kits::list': return listKits()
    case 'directory::registry::kits::list': return search(payload)
    case 'directory::registry::kits::info': return {
      kit: {...kit(payload.kit), version: payload.version ?? '2.0.0', license: 'MIT',
        agents: [{ id: payload.version ? 'old agent' : 'new agent' }], skills: [{ id: 'review' }], workers: [{ name: 'github' }] },
      versions: [{version: '2.0.0'}, {version: '1.0.0'}],
    }
    case 'directory::download-kit': return download()
    case 'directory::kits::plan': return { plan }
    default: throw Error(`Unexpected ${fn}`)
  }
})
const host = { iii: { call, on: () => () => {}, observe: () => () => {} } } as unknown as Host
function App({ start }: { start: KitsRoute }) {
  const [route, setRoute] = useState(start)
  return <KitsView host={host} panelSide="left" nav={null} route={route} onRoute={setRoute} onOpenEntry={() => {}} />
}
let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.clearAllMocks()
  pane.narrow = false
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(() => {
  act(() => root.unmount())
  document.body.replaceChildren()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})
const start = (view: 'home' | 'install' = 'install') => act(async () => root.render(<App start={{view}} />))
const tick = (ms = 250) => act(async () => { await vi.advanceTimersByTimeAsync(ms) })
const input = (name = 'Search the registry') => document.querySelector<HTMLInputElement>(`input[aria-label="${name}"]`)!
const type = (value: string, target = input()) => act(async () => {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(target, value)
  target.dispatchEvent(new Event('input', {bubbles: true}))
})
const key = (value: string) => act(async () => {
  document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', {key: value, bubbles: true, cancelable: true}))
})
const button = (label: string) => [...document.querySelectorAll('button')].find(b => b.textContent === label)!
const click = (label: string) => act(async () => button(label).click())

it('pages in registry order, groups installed kits and restores the active row and query', async () => {
  search.mockResolvedValueOnce(page(['iii/workflow',id], 'a+/?=')).mockResolvedValueOnce(page(['iii/other']))
  await start()
  expect(document.activeElement).toBe(input())
  await type('pull')
  await tick(249)
  expect(search).not.toHaveBeenCalled()
  await tick(1)
  await click('Load more')
  await tick(0)
  expect(search).toHaveBeenLastCalledWith({search:'pull',cursor:'a+/?='})
  expect([...document.querySelectorAll<HTMLElement>('[data-result]')].map(r => r.dataset.result)).toEqual([id,'iii/other','iii/workflow'])
  expect(document.querySelector('b')).toBeNull()
  expect(document.activeElement?.getAttribute('data-result')).toBe('iii/other')
  await key('ArrowUp')
  await key('ArrowUp')
  await key('ArrowDown')
  await key('ArrowUp')
  expect(document.activeElement).toBe(input())
  await key('Enter')
  expect(document.body.textContent).toContain('new agent')
  expect(download).not.toHaveBeenCalled()
  await click('Results for “pull”')
  expect(input().value).toBe('pull')
  expect(document.activeElement?.getAttribute('data-result')).toBe(id)
  await key('Escape')
  expect(input().value).toBe('')
  expect(document.activeElement).toBe(input())
})

it('uses the selected release, shows both warnings once and leaves apply to the final button', async () => {
  pane.narrow = true
  await start('home')
  await click('Install kit')
  expect(input('Filter installed kits')).toBeNull()
  await type('pull')
  await tick()
  await key('Enter')
  await act(async () => {
    const select = document.querySelector('select')!
    select.value = '1.0.0'
    select.dispatchEvent(new Event('change', { bubbles: true }))
  })
  expect(document.body.textContent).toContain('old agent')
  await click('Review install')
  expect(call).toHaveBeenCalledWith('directory::download-kit', {kit:`${id}@1.0.0`}, expect.anything())
  expect(document.querySelectorAll('[aria-label="Warnings"] li')).toHaveLength(2)
  expect(button('Install').disabled).toBe(false)
  expect(call.mock.calls.some(([fn]) => fn.endsWith('::apply'))).toBe(false)
  await click(id)
  expect(document.body.textContent).toContain('old agent')
  await click('Continue review')
  expect(download).toHaveBeenCalledTimes(1)
  await click('Not now')
  expect(input().value).toBe('pull')
  expect(document.activeElement?.getAttribute('data-result')).toBe(id)
})

it('plans again if the pending install expires while the catalog is open', async () => {
  await start()
  await type(`${id}@1.0.0`)
  await key('Enter')
  await click('Not now')
  vi.setSystemTime(Date.now() + day)
  await key('Enter')
  expect(download).toHaveBeenCalledTimes(2)
  expect(button('Install')).toBeTruthy()
  expect(call.mock.calls.some(([fn]) => fn.endsWith('::apply'))).toBe(false)
})

it.each(['plan', 'up_to_date'])('keeps a newer sidebar search when a late %s arrives', async status => {
  let resolve!: (result: DownloadResult) => void
  download.mockReturnValueOnce(new Promise(done => { resolve = done }))
  await start()
  await type(`${id}@1.0.0`)
  await key('Enter')
  expect(input().readOnly).toBe(true)
  await type('other', input('Filter installed kits'))
  await click('Search the registry for “other”')
  await act(async () => resolve(status === 'plan' ? { plan } : { status: 'up_to_date', kit: id }))
  expect(listKits).toHaveBeenCalledTimes(2)
  expect(input().value).toBe('other')
  expect(input().readOnly).toBe(false)
  await tick()
  expect(search).toHaveBeenLastCalledWith({ search: 'other' })
})

it('opens the installed kit for an up-to-date response without newer navigation', async () => {
  download.mockResolvedValueOnce({ status: 'up_to_date', kit: installed.kit })
  await start()
  await type('iii/workflow@latest')
  await key('Enter')
  expect(button('Remove kit')).toBeTruthy()
})

it('keeps a pasted reference through independent search and planning failures, retries and opens review', async () => {
  search.mockRejectedValueOnce(Error('list unavailable'))
  download.mockRejectedValueOnce(Error('D510 not found'))
  await start()
  await type(`${id}@1.0.0`)
  await tick()
  expect(document.body.textContent).toContain('list unavailable')
  await key('Enter')
  expect(input().value).toBe(`${id}@1.0.0`)
  expect(document.body.textContent).toContain('D510')
  await click('Try again')
  await tick()
  expect(search).toHaveBeenCalledTimes(2)
  await key('Enter')
  expect(button('Install')).toBeTruthy()
  await click('Install')
  expect(call).toHaveBeenCalledWith('directory::kits::apply', {plan_id:'p1', decisions: {}, remove_workers: []}, expect.anything())
})

it('waits for installed kits on Enter but leaves explicit discovery available', async () => {
  let resolve!: (listing: Awaited<ReturnType<typeof listKits>>) => void
  listKits.mockReturnValueOnce(new Promise(done => { resolve = done }))
  await start('home')
  const local = input('Filter installed kits')
  local.focus()
  await type('workflow', local)
  await key('Enter')
  expect(input()).toBeNull()
  await click('Install kit')
  expect(input().value).toBe('')
  await act(async () => resolve({ kits: [installed], pending: [] }))
  local.focus()
  await key('Enter')
  expect(button('Remove kit')).toBeTruthy()
})

it('opens the suggested installed kit on Enter without searching the registry', async () => {
  await start('home')
  const local = input('Filter installed kits')
  local.focus()
  await type('workfow', local)
  expect(document.body.textContent).toContain('Did you mean')
  expect(document.querySelector('[data-dir-row]')?.textContent).toContain(installed.kit)
  await key('Enter')
  await tick()
  expect(search).not.toHaveBeenCalled()
  expect(button('Remove kit')).toBeTruthy()
})

it('keeps explicit registry search available alongside a local suggestion', async () => {
  await start('home')
  await type('workfow', input('Filter installed kits'))
  expect(document.body.textContent).toContain('Did you mean')
  await click('Search the registry for “workfow”')
  expect(input().value).toBe('workfow')
  await tick()
  expect(search).toHaveBeenCalledWith({ search: 'workfow' })
})

it('opens discovery on Enter for a confirmed local miss, even with no installed kits', async () => {
  listKits.mockResolvedValueOnce({ kits: [], pending: [] })
  await start('home')
  const local = input('Filter installed kits')
  local.focus()
  await type('workflow', local)
  expect(input()).toBeNull()
  await key('Enter')
  expect(input().value).toBe('workflow')
})

it('does not infer a local miss from a failed refresh of installed kits', async () => {
  await start()
  listKits.mockRejectedValueOnce(Error('listing failed'))
  await type(`${id}@1.0.0`)
  await key('Enter')
  expect(document.body.textContent).toContain('listing failed')
  const local = input('Filter installed kits')
  local.focus()
  await type('other', local)
  await key('Enter')
  expect(input()).toBeNull()
  expect(button('Install')).toBeTruthy()
})

it('rejects late results and keeps the sidebar filter independent', async () => {
  await start('home')
  const local = input('Filter installed kits')
  await type('kanb',local)
  expect(search).not.toHaveBeenCalled()
  await click('Search the registry for “kanb”')
  expect(input().value).toBe('kanb')
  let resolve!: (value: ReturnType<typeof page>) => void
  search.mockReturnValueOnce(new Promise(done => { resolve = done }))
  await type('pu')
  await tick()
  await type('pul')
  await type('pull')
  await tick()
  await act(async () => resolve(page(['old/result'])))
  expect(document.body.textContent).not.toContain('old/result')
  expect(local.value).toBe('kanb')
  await type('new',local)
  expect(input().value).toBe('pull')
  search.mockResolvedValueOnce(page([]))
  await type('absent')
  await tick()
  expect(document.body.textContent).toContain('No kits found for “absent”')
})

it('does not offer a reinstall in an installed registry detail', async () => {
  search.mockResolvedValueOnce(page(['iii/workflow']))
  await start()
  await tick()
  await key('Enter')
  expect(button('Review install')).toBeUndefined()
  expect(button('Back to results')).toBeTruthy()
  expect(download).not.toHaveBeenCalled()
})

it('opens the installed page for a matching reference and returns to the field', async () => {
  await start()
  await type('iii/workflow@1')
  await key('Enter')
  expect(button('Remove kit')).toBeTruthy()
  expect(download).not.toHaveBeenCalled()
  await click('Results for “iii/workflow@1”')
  expect(input().value).toBe('iii/workflow@1')
  expect(document.activeElement).toBe(input())
})

it('routes the chat list action to discovery even when the project has no kits', async () => {
  const open = vi.fn()
  const chat = { panels: { open } } as unknown as Host
  await act(async () => root.render(<KitListView input={{}} output={{ kits: [] }} host={chat} />))
  await click('Install kit')
  expect(open).toHaveBeenCalledWith({ pageId: 'directory', context: { collection: 'kits', action: 'install' } })
})

it.each(['1.0.0', '>=1, <2'])('plans %s directly while listing remains offline', async version => {
  search.mockRejectedValueOnce(Error('D520 offline'))
  await start()
  await type(`${id}@${version}`)
  await tick()
  expect(document.body.textContent).toContain('D520 offline')
  await key('Enter')
  expect(call).toHaveBeenCalledWith('directory::download-kit', { kit: `${id}@${version}` }, expect.anything())
  expect(button('Install')).toBeTruthy()
  expect(call.mock.calls.some(([fn]) => fn.endsWith('::apply'))).toBe(false)
})

it('clears planning errors when switching releases', async () => {
  download.mockRejectedValueOnce(Error('D521 incompatible_engine'))
  await start()
  await tick()
  await key('Enter')
  await click('Review install')
  expect(document.body.textContent).toContain('D521')
  await act(async () => {
    const select = document.querySelector('select')!
    select.value = '1.0.0'
    select.dispatchEvent(new Event('change', { bubbles: true }))
  })
  expect(document.body.textContent).toContain('old agent')
  expect(document.body.textContent).not.toContain('D521')
})
