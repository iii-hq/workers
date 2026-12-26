/**
 * The workspaces stress page (`/workspaces-stress.html`, dev server only): the
 * real `App` with six workspaces over a made-up engine. `workspaces.spec.ts`
 * clicks between them and reads what a switch costs, what it loses, and what
 * the workspaces out of sight go on doing.
 *
 * The chat, Traces and Workers workspaces are the console's own pages. The
 * Notes workspaces stand for a worker's page: other people's React, with the
 * timer, animation, observer, key, field and open panel such pages have. The
 * one called `fresh` is the same page, not registered as resumable.
 *
 * No StrictMode here, unlike `main.tsx`: it mounts everything twice in
 * development, and this page counts mounts.
 */

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { createPortal } from 'react-dom'
import { createRoot } from 'react-dom/client'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { __setIiiClientDepsForTests, getIiiClient } from '@/lib/iii-client'
import { getPageCommands } from '@/lib/page-commands'
import { ScopedExtension } from '@/lib/ui-loader'
import { registerExtPage } from '@/lib/ui-slots'
import { chatSessionScreen } from '@/lib/workspace-tabs'
import type { PageRenderProps } from '@/types/injectable-ui'
import { App } from '../App'
import { createWorkspacesSdk, STRESS_SESSION_ID } from './workspaces-sdk'
import '../index.css'

/** What the Notes pages did so far, by pane. */
interface PageWork {
  frames: number
  polls: number
}

declare global {
  interface Window {
    __workspaces?: {
      calls: Record<string, number>
      observers: () => Record<string, number>
      rename: (title: string) => Promise<void>
      pages: Record<string, PageWork>
      commands: () => string[]
    }
  }
}

const POLL_MS = 100
const pages: Record<string, PageWork> = {}

function Notes({ paneId = '', commands }: PageRenderProps) {
  const [rows, setRows] = useState(0)
  const [text, setText] = useState('')
  const [open, setOpen] = useState(false)
  pages[paneId] ??= { frames: 0, polls: 0 }
  const work = pages[paneId]

  useEffect(() => {
    let current = true
    let stopObserving: (() => void) | undefined
    const read = async () => {
      const client = await getIiiClient()
      const answer = await client.call<{ rows: number }>('stress::rows')
      if (current) setRows(answer.rows)
    }
    void read()
    void getIiiClient().then((client) => {
      if (!current) return
      const off = client.on(`stress::notes::${paneId}`, () => void read())
      const offObserver = client.observe(
        'stress::on-changed',
        `stress::notes::${paneId}::${client.browserId}`,
      )
      stopObserving = () => {
        offObserver()
        off()
      }
    })
    const timer = window.setInterval(() => {
      work.polls += 1
    }, POLL_MS)
    let frame = requestAnimationFrame(function draw() {
      work.frames += 1
      frame = requestAnimationFrame(draw)
    })
    return () => {
      current = false
      stopObserving?.()
      window.clearInterval(timer)
      cancelAnimationFrame(frame)
    }
  }, [paneId, work])

  useEffect(
    () =>
      commands?.register([{ id: 'note', title: 'New note', run: () => {} }]),
    [commands],
  )

  return (
    <section aria-label="notes" className="flex h-full">
      <ul
        data-stress="scroll"
        className="min-h-0 flex-1 animate-pulse overflow-auto"
      >
        {Array.from({ length: rows }, (_, index) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: the rows never move.
          <li key={index}>Note {index}</li>
        ))}
      </ul>
      <textarea
        aria-label="note"
        value={text}
        onChange={(event) => setText(event.target.value)}
      />
      <details open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
        <summary>Details</summary>
        <p>An open panel</p>
      </details>
      {open && createPortal(<p data-stress="popup">A popup</p>, document.body)}
    </section>
  )
}

for (const [id, resumable] of [
  ['notes', true],
  ['fresh', false],
] as const)
  registerExtPage({
    id,
    title: id,
    resumable,
    scope: 'stress',
    path: 'stress/page.js',
    // As the loader registers a worker's page.
    render: (props) => (
      <ScopedExtension
        scope="stress"
        path="stress/page.js"
        resumable={resumable}
      >
        <Notes {...props} />
      </ScopedExtension>
    ),
  })

const workspace = (id: string, screen: string) => ({
  id,
  name: id,
  columns: 1,
  screens: [screen],
  paneIds: [`${id}-pane`],
})
const engine = createWorkspacesSdk({
  tabs: [
    workspace('notes-1', 'ext:notes'),
    workspace('chat', chatSessionScreen(STRESS_SESSION_ID)),
    workspace('traces', 'traces'),
    workspace('workers', 'workers'),
    workspace('notes-2', 'ext:notes'),
    workspace('fresh', 'ext:fresh'),
  ],
  activeTabId: 'notes-1',
})

__setIiiClientDepsForTests({
  resolveWsUrl: () => 'ws://stress.invalid/ws',
  resolveNamespace: async () => undefined,
  registerWorker: () => engine.sdk,
})

window.__workspaces = {
  calls: engine.calls,
  observers: engine.observers,
  rename: engine.rename,
  pages,
  commands: () =>
    getPageCommands()
      .filter((entry) => entry.source === 'page')
      .map((entry) => entry.paneId ?? ''),
}

document.documentElement.dataset.theme = 'light'
const root = document.getElementById('root')
if (!root) throw new Error('missing #root container')
createRoot(root).render(
  <QueryClientProvider client={new QueryClient()}>
    <TooltipProvider>
      <App />
    </TooltipProvider>
  </QueryClientProvider>,
)
