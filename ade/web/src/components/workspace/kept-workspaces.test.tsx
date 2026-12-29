// @vitest-environment jsdom

import { act, createContext, use, useContext, useEffect, useRef } from 'react'
import { createPortal } from 'react-dom'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogTitle,
} from '@/components/shadcn/alert-dialog'
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/Dialog'
import { ScopedExtension } from '@/lib/ui-loader'
import {
  dirtyReasonsForTab,
  reportPaneDirty,
  resetDirtyRegistry,
  setPaneDirty,
} from '@/lib/workspace-guards'
import {
  answerForPopups,
  KeptWorkspace,
  keepRecent,
  MAX_KEPT_WORKSPACES,
  useKeptWorkspaces,
} from './kept-workspaces'

const Tokens = createContext(0)
let renders: Record<string, number> = {}
let running: Set<string>

function Page({ id, extra }: { id: string; extra?: React.ReactNode }) {
  renders[id] = (renders[id] ?? 0) + 1
  const tokens = useContext(Tokens)
  useEffect(() => {
    running.add(id)
    reportPaneDirty(id, `${id}-pane`, 'a draft')
    return () => {
      running.delete(id)
      reportPaneDirty(id, `${id}-pane`, false)
    }
  }, [id])
  return (
    <>
      <input aria-label={id} />
      <output>{tokens}</output>
      {extra}
      {createPortal(<div data-popup={id}>popup</div>, document.body)}
    </>
  )
}

function Workspaces({
  open,
  active,
  tokens = 0,
  extra,
}: {
  open: string[]
  active: string
  tokens?: number
  extra?: Record<string, React.ReactNode>
}) {
  const panes = useRef<HTMLElement>(null)
  const kept = useKeptWorkspaces(active, open, panes)
  return (
    <Tokens.Provider value={tokens}>
      <main ref={panes}>
        {kept.map((id) => (
          <KeptWorkspace key={id} shown={id === active}>
            {id === active ? (
              <section data-workspace-id={id} {...answerForPopups}>
                <Page id={id} extra={extra?.[id]} />
              </section>
            ) : null}
          </KeptWorkspace>
        ))}
      </main>
    </Tokens.Provider>
  )
}

let root: Root
let host: HTMLElement
const show = (props: Parameters<typeof Workspaces>[0]) =>
  act(async () => root.render(<Workspaces {...props} />))
const mounted = () =>
  [...host.querySelectorAll('input')].map((input) =>
    input.getAttribute('aria-label'),
  )
const field = (id: string) =>
  host.querySelector<HTMLInputElement>(`input[aria-label="${id}"]`)
const popupShown = (id: string) =>
  document
    .querySelector(`[data-popup="${id}"]`)
    ?.hasAttribute('data-out-of-sight') === false

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  renders = {}
  running = new Set()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  resetDirtyRegistry()
  vi.unstubAllGlobals()
})

it('keeps the most recent workspaces, and drops closed ones', () => {
  const open = ['a', 'b', 'c', 'd']
  let kept: readonly string[] = []
  for (const id of open) kept = keepRecent(kept, id, open)
  expect(MAX_KEPT_WORKSPACES).toBe(3)
  expect(kept).toEqual(['d', 'c', 'b'])
  expect(keepRecent(kept, 'd', open)).toBe(kept)
  expect(keepRecent(kept, 'b', ['b', 'd'])).toEqual(['b', 'd'])
})

it('holds a hidden workspace still and gives it back as it was', async () => {
  const open = ['a', 'b']
  await show({ open, active: 'a' })
  const input = field('a')
  if (input) input.value = 'half a thought'
  input?.focus()
  await show({ open, active: 'b' })
  expect(document.activeElement).toBe(document.body)
  expect([...running]).toEqual(['b'])
  expect(popupShown('a')).toBe(false)
  expect(popupShown('b')).toBe(true)

  const before = renders.a
  for (let tokens = 1; tokens <= 5; tokens++)
    await show({ open, active: 'b', tokens })
  expect(renders.a).toBe(before)

  await show({ open, active: 'a', tokens: 5 })
  expect(field('a')).toBe(input)
  expect(field('a')?.value).toBe('half a thought')
  expect(
    host.querySelector('[data-workspace-id="a"] output')?.textContent,
  ).toBe('5')
  expect([...running]).toEqual(['a'])
  expect(popupShown('a')).toBe(true)
  expect(popupShown('b')).toBe(false)
})

it('unmounts a workspace past the limit, and a closed one at once', async () => {
  const open = ['a', 'b', 'c', 'd']
  for (const active of open) await show({ open, active })
  expect(mounted()).toEqual(['b', 'c', 'd'])
  await show({ open: ['b', 'd'], active: 'd' })
  expect(mounted()).toEqual(['b', 'd'])
  expect(document.querySelector('[data-popup="c"]')).toBeNull()
})

it('never moves the DOM of a workspace it keeps', async () => {
  const open = ['b', 'a', 'c']
  await show({ open, active: 'b' })
  const moved = vi.fn()
  const observer = new MutationObserver((records) => {
    for (const record of records)
      for (const node of record.removedNodes) moved(node)
  })
  const main = host.querySelector('main')
  if (main) observer.observe(main, { childList: true })
  for (const active of ['a', 'c', 'b', 'a']) await show({ open, active })
  await show({ open: ['c', 'b', 'a'], active: 'a' })
  observer.disconnect()
  expect(moved).not.toHaveBeenCalled()
})

it('keeps unsaved work on record until the workspace is dropped', async () => {
  const open = ['a', 'b', 'c', 'd']
  await show({ open, active: 'a' })
  await show({ open, active: 'b' })
  expect(dirtyReasonsForTab('a')).toEqual(['a draft'])
  await show({ open, active: 'c' })
  await show({ open, active: 'd' })
  expect(mounted()).not.toContain('a')
  expect(dirtyReasonsForTab('a')).toEqual([])
})

it('leaves what a page keeps by itself on record when its workspace is dropped', async () => {
  // As the IDE: it puts unsaved edits aside for its next mount and says so once.
  function Editor() {
    useEffect(() => setPaneDirty('a', 'editor', 'main.ts'), [])
    return null
  }
  const open = ['a', 'b', 'c', 'd']
  await show({ open, active: 'a', extra: { a: <Editor /> } })
  for (const active of ['b', 'c', 'd']) await show({ open, active })
  expect(mounted()).not.toContain('a')
  expect(dirtyReasonsForTab('a')).toEqual(['main.ts'])
})

it('forgets unsaved work that was saved out of sight', async () => {
  let dirty = true
  function Saves() {
    useEffect(() => {
      if (!dirty) return
      reportPaneDirty('a', 'form', 'a form')
      return () => reportPaneDirty('a', 'form', false)
    }, [])
    return null
  }
  const open = ['a', 'b']
  const extra = { a: <Saves /> }
  await show({ open, active: 'a', extra })
  await show({ open, active: 'b', extra })
  await show({ open, active: 'a', extra })
  expect(dirtyReasonsForTab('a')).toEqual(['a form', 'a draft'])
  await show({ open, active: 'b', extra })
  dirty = false
  await show({ open, active: 'a', extra })
  expect(dirtyReasonsForTab('a')).toEqual(['a draft'])
})

it('keeps a page that waits for something of its own', async () => {
  let resolve = (_value: string) => {}
  const promise = new Promise<string>((done) => {
    resolve = done
  })
  let asked = false
  let starts = 0
  function Slow() {
    return asked ? <em>{use(promise)}</em> : null
  }
  function Counts() {
    useEffect(() => void starts++, [])
    return <Slow />
  }
  const extra = () => ({
    a: (
      <ScopedExtension scope="w" path="w">
        <Counts />
      </ScopedExtension>
    ),
  })
  await show({ open: ['a'], active: 'a', extra: extra() })
  asked = true
  await show({ open: ['a'], active: 'a', extra: extra() })
  await act(async () => resolve('there'))
  expect(host.querySelector('em')?.textContent).toBe('there')
  expect(starts).toBe(1)
})

it.each([
  ['an embedded page', <iframe key="x" title="x" src="about:blank" />, false],
  ['a mark', <i key="x" data-unmount-when-left="" />, false],
  ['a frame without scripts', <iframe key="x" title="x" sandbox="" />, true],
])('leaves a workspace holding %s: kept %#', async (_, node, kept) => {
  const open = ['a', 'b']
  await show({ open, active: 'a', extra: { a: node } })
  await show({ open, active: 'b' })
  expect(mounted()).toEqual(kept ? ['a', 'b'] : ['b'])
})

it.each([
  [
    'an open dialog',
    <Dialog key="x" open>
      <DialogContent>
        <DialogTitle>New chat</DialogTitle>
      </DialogContent>
    </Dialog>,
    false,
  ],
  [
    'an open question',
    <AlertDialog key="x" open>
      <AlertDialogContent>
        <AlertDialogTitle>Delete it?</AlertDialogTitle>
      </AlertDialogContent>
    </AlertDialog>,
    false,
  ],
  ['a dialog on its way out', <i key="x" role="dialog" data-closed="" />, true],
])('leaves a workspace with %s: kept %#', async (_, node, kept) => {
  const open = ['a', 'b']
  await show({ open, active: 'a', extra: { a: node } })
  await show({ open, active: 'b' })
  expect(mounted()).toEqual(kept ? ['a', 'b'] : ['b'])
})

it('pauses media in the workspace left behind', async () => {
  const pause = vi
    .spyOn(HTMLMediaElement.prototype, 'pause')
    .mockImplementation(() => {})
  const open = ['a', 'b']
  // biome-ignore lint/a11y/useMediaCaption: nothing is heard in a test.
  await show({ open, active: 'a', extra: { a: <audio /> } })
  await show({ open, active: 'b' })
  expect(pause).toHaveBeenCalledOnce()
  pause.mockRestore()
})

it('does the same for a popup of the workspace left behind', async () => {
  const pause = vi
    .spyOn(HTMLMediaElement.prototype, 'pause')
    .mockImplementation(() => {})
  const popup = createPortal(
    <div>
      {/* biome-ignore lint/a11y/useMediaCaption: nothing is heard in a test. */}
      <audio />
      <iframe title="x" src="about:blank" />
    </div>,
    document.body,
  )
  const open = ['a', 'b']
  await show({ open, active: 'a', extra: { a: popup } })
  await show({ open, active: 'b' })
  expect(pause).toHaveBeenCalledOnce()
  expect(mounted()).toEqual(['b'])
  pause.mockRestore()
})

it.each([true, false])(
  'resumes what a worker mounts only if it says it can: %s',
  async (resumable) => {
    let mounts = 0
    const log: string[] = []
    function WorkerPage() {
      const name = useRef(0)
      if (name.current === 0) name.current = ++mounts
      useEffect(() => {
        log.push(`start ${name.current}`)
        return () => void log.push(`stop ${name.current}`)
      }, [])
      return <b>{name.current}</b>
    }
    const open = ['a', 'b']
    const extra = {
      a: (
        <ScopedExtension scope="w" path="w" resumable={resumable}>
          <WorkerPage />
        </ScopedExtension>
      ),
    }
    await show({ open, active: 'a', extra })
    await show({ open, active: 'b', extra })
    await show({ open, active: 'a', extra })
    expect(log).toEqual(['start 1', 'stop 1', `start ${resumable ? 1 : 2}`])
  },
)
