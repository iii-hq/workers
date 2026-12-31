// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { subscribeObserved } from '@/lib/observe-events'
import { DISMISSED_KEY, HANDED_OUT, HandedOutNotice } from './HandedOutNotice'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))
vi.mock('@/lib/observe-events', () => ({ subscribeObserved: vi.fn() }))
vi.mock('@/lib/backend', () => ({ getDefaultBackend: () => ({ id: 'real' }) }))

let root: Root
let host: HTMLDivElement
let emit: (event: unknown) => void
let record: unknown[]
const stop = vi.fn()

const ago = (minutes: number) =>
  new Date(Date.now() - minutes * 60_000).toISOString()
const went = (name: string, minutes: number) => ({
  name,
  ref: `secret://${name}`,
  worker: 'ide',
  at: ago(minutes),
})

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  window.localStorage.clear()
  record = []
  call.mockImplementation(async (id: string) => {
    if (id === 'secrets::once::handed-out') return { handed_out: record }
    throw new Error(`unexpected ${id}`)
  })
  vi.mocked(subscribeObserved).mockImplementation(async (_id, _on, handler) => {
    emit = handler as typeof emit
    return stop
  })
  host = document.body.appendChild(document.createElement('div'))
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

async function load() {
  root = createRoot(host)
  await act(async () => root.render(<HandedOutNotice />))
}
const reload = async () => {
  await act(async () => root.unmount())
  await load()
}
const tell = (event: unknown) => act(async () => emit(event))
const lines = () =>
  [...host.querySelectorAll('li')].map((each) => each.textContent)
const ok = () => act(async () => host.querySelector('button')?.click())

describe('a saved secret that went to a worker', () => {
  it('is said until somebody dismisses it, also after a reload', async () => {
    await load()
    expect(vi.mocked(subscribeObserved).mock.calls[0][0]).toBe(HANDED_OUT)
    expect(host.textContent).toBe('')
    record = [went('ACME_TOKEN', 1)]
    await tell(record[0])
    const title = 'Your saved ACME_TOKEN went to ide, once'
    expect(host.textContent).toContain(title)
    await reload()
    expect(host.textContent).toContain(title)
    await ok()
    expect(host.textContent).toBe('')
    await reload()
    expect(host.textContent).toBe('')
  })

  it('names every one of them, and none twice', async () => {
    record = [went('B_KEY', 1), went('A_KEY', 2)]
    await load()
    await tell(record[0])
    for (const name of ['C_KEY', 'D_KEY', 'E_KEY']) await tell(went(name, 0))
    expect(lines()).toEqual([
      'A_KEY to ide',
      'B_KEY to ide',
      'C_KEY to ide',
      'D_KEY to ide',
      'E_KEY to ide',
    ])
  })

  it('names one that went twice twice, also when only the first was dismissed', async () => {
    record = [went('ACME_KEY', 9)]
    await load()
    await ok()
    record = [went('ACME_KEY', 1), went('ACME_KEY', 4), ...record]
    await reload()
    expect(lines()).toEqual(['ACME_KEY to ide', 'ACME_KEY to ide'])
  })

  it('shows what this page never heard, but nothing from before a first look', async () => {
    record = [went('NEW_KEY', 5), went('OLD_KEY', 3 * 24 * 60)]
    await load()
    expect(host.textContent).toContain('NEW_KEY')
    expect(host.textContent).not.toContain('OLD_KEY')
  })

  // Prevents: one time for all, which also hides what nobody was shown.
  it('hides only what was shown when somebody pressed OK', async () => {
    const early = went('EARLY_KEY', 10)
    call.mockRejectedValueOnce(new Error('starting'))
    await load()
    // Another tab, or the worker just starting: EARLY_KEY was never read here.
    call.mockRejectedValueOnce(new Error('starting'))
    await tell(went('LATE_KEY', 1))
    expect(host.textContent).toContain('LATE_KEY')
    await ok()
    record = [early]
    await reload()
    expect(host.textContent).toContain('EARLY_KEY')
  })

  it('reads the record with the next one when it could not before', async () => {
    call.mockRejectedValueOnce(new Error('starting'))
    await load()
    record = [went('B_KEY', 1), went('A_KEY', 2)]
    await tell(record[0])
    expect(lines()).toEqual(['A_KEY to ide', 'B_KEY to ide'])
  })

  // Prevents: a limit that moves on with the clock.
  it('is still there days later when nobody dismissed it', async () => {
    record = [went('ACME_TOKEN', 5)]
    await load()
    const kept = window.localStorage.getItem(DISMISSED_KEY) ?? ''
    vi.spyOn(Date, 'now').mockReturnValue(Date.now() + 4 * 24 * 60 * 60_000)
    await reload()
    expect(host.textContent).toContain('ACME_TOKEN')
    expect(window.localStorage.getItem(DISMISSED_KEY)).toBe(kept)
  })

  it('shows nothing for what it cannot read or while secrets is away, and stops listening when it goes', async () => {
    call.mockRejectedValue(new Error('gone'))
    await load()
    for (const odd of [null, 'x', {}, { name: 1, worker: 'ide' }])
      await tell(odd)
    expect(host.textContent).toBe('')
    await act(async () => root.render(null))
    expect(stop).toHaveBeenCalledOnce()
  })

  it('gives the focus back to where it was', async () => {
    const field = document.body.appendChild(document.createElement('input'))
    await load()
    await tell(went('ACME_TOKEN', 0))
    field.focus()
    host.querySelector('button')?.focus()
    // The window goes and comes back: the button gets it from nowhere.
    host.querySelector('button')?.blur()
    host.querySelector('button')?.focus()
    await ok()
    expect(document.activeElement).toBe(field)
    field.remove()
  })
})
