// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ChecklistState } from './checklist'
import { useChecklist } from './use-checklist'

type Props = Parameters<typeof useChecklist>[0]

const list = (label: string): ChecklistState => ({
  list: { items: [{ label, status: 'pending' }] },
  finished: [
    { items: [{ label: `${label} done`, status: 'completed' }], finishedAt: 1 },
  ],
})

function deferred() {
  let resolve!: (v: ChecklistState) => void
  let reject!: (e: unknown) => void
  const promise = new Promise<ChecklistState>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

let root: Root | null = null
let seen: ChecklistState | undefined

function Probe(props: Props) {
  seen = useChecklist(props)
  return null
}

const base = (read: Props['read']): Props => ({
  read,
  conversationId: 'a',
  draft: false,
  refreshKey: '',
  streaming: false,
})

async function render(props: Props) {
  await act(async () => root?.render(<Probe {...props} />))
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
  seen = undefined
})

afterEach(async () => {
  if (root) await act(async () => root?.unmount())
  root = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

describe('useChecklist', () => {
  it('drops a reply for a previous conversation', async () => {
    const first = deferred()
    const read = vi
      .fn()
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(new Promise(() => {}))
    await render(base(read))
    await render({ ...base(read), conversationId: 'b' })
    await act(async () => first.resolve(list('old')))
    expect(seen).toEqual({ list: null, finished: [] })
    expect(read).toHaveBeenLastCalledWith('b')
  })

  it('never lets a slower earlier read overwrite a newer one', async () => {
    const slow = deferred()
    const fast = deferred()
    const read = vi
      .fn()
      .mockReturnValueOnce(slow.promise)
      .mockReturnValueOnce(fast.promise)
    await render(base(read))
    await render({ ...base(read), refreshKey: 't1:done' })
    await act(async () => fast.resolve(list('new')))
    await act(async () => slow.resolve(list('old')))
    expect(seen?.list?.items[0]?.label).toBe('new')
    expect(seen?.finished[0]?.items[0]?.label).toBe('new done')
  })

  it('keeps the list when a read fails', async () => {
    const read = vi
      .fn()
      .mockResolvedValueOnce(list('kept'))
      .mockRejectedValueOnce(new Error('down'))
    await render(base(read))
    await render({ ...base(read), streaming: true })
    expect(read).toHaveBeenCalledTimes(2)
    expect(seen?.list?.items[0]?.label).toBe('kept')
    expect(seen?.finished).toHaveLength(1)
  })

  it('never reads for a draft conversation', async () => {
    const read = vi.fn()
    await render({ ...base(read), draft: true })
    expect(read).not.toHaveBeenCalled()
    expect(seen).toEqual({ list: null, finished: [] })
  })

  it('reads again on a new refresh key and on a streaming flip', async () => {
    const read = vi.fn().mockResolvedValue({ list: null, finished: [] })
    await render(base(read))
    await render({ ...base(read), refreshKey: 't1:running' })
    await render({ ...base(read), refreshKey: 't1:running', streaming: true })
    await render({ ...base(read), refreshKey: 't1:running', streaming: true })
    expect(read).toHaveBeenCalledTimes(3)
  })
})
