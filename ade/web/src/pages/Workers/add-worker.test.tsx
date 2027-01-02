// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { AddWorkerDialog } from './add-worker'
import type { ComposeApi, Project } from './compose-api'
import type { Actions } from './index'
import * as model from './model'

vi.mock('./model', { spy: true })
vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

const project: Project = {
  file: '/srv/worker-compose.yaml',
  namespace: null,
  engine_url: null,
  startup_timeout: null,
  stop_timeout: null,
  containers: [
    {
      name: 'mail',
      source: 'path',
      ref: '/srv/mail',
      version: null,
      resolved: null,
      start_after: [],
      environment: [],
      run: null,
    },
  ],
}
const inspect = vi.fn(async () => ({
  path: '/srv/notes',
  exists: true,
  manifest: {
    path: '/srv/notes',
    name: 'notes',
    language: 'node',
    description: null,
    dependencies: ['mail'],
    start: 'node index.js',
    bin: null,
  },
  run_found: null,
  checkouts: [],
  workers: [],
}))
const api = { inspect } as unknown as ComposeApi
const actions = { busy: false, idle: [] } as unknown as Actions
const engine = new Set<string>()

let root: Root
beforeEach(() => {
  vi.useFakeTimers()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(() => {
  act(() => root.unmount())
  document.body.replaceChildren()
  vi.useRealTimers()
})

const render = (current: Project) =>
  act(async () =>
    root.render(
      <AddWorkerDialog
        open
        onOpenChange={() => {}}
        api={api}
        actions={actions}
        project={current}
        engine={engine}
        onAdded={() => {}}
      />,
    ),
  )

// The plan is made in an effect that runs on the declared names and draws the
// dialog again. Names that were new on every draw would never let it rest.
it('plans a local worker again when the project changed, not on a redraw', async () => {
  await render(project)
  const local = [...document.querySelectorAll('button')].find(
    (button) => button.textContent === 'Local path',
  )
  await act(async () => local?.click())
  await act(async () => vi.advanceTimersByTime(300))
  expect(inspect).toHaveBeenCalledExactlyOnceWith('/srv')
  expect(document.body.textContent).toContain('Runs from /srv/notes')

  // Only the planning effect shortens the path of a folder that exists.
  const planned = vi.mocked(model.shortPath)
  planned.mockClear()
  await render(project)
  await render(project)
  expect(planned).not.toHaveBeenCalled()

  await render({ ...project, containers: [...project.containers] })
  expect(planned).toHaveBeenCalledTimes(1)
})
