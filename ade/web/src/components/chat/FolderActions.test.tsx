// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { registerExtFolderAction } from '@/lib/ui-slots'
import type { FolderActionProps } from '@/types/injectable-ui'
import { DirectoryPicker } from './DirectoryPicker'

vi.mock('@/lib/backend/folders', async (original) => ({
  ...(await original<object>()),
  listSavedFolders: async () => [],
}))

let root: Root
const offs: Array<() => void> = []
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener() {},
    removeEventListener() {},
  }))
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  for (const off of offs.splice(0)) off()
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

/** Like the ide's: only for a folder without a repository. */
const Action = ({ workingDir, disabled }: FolderActionProps) =>
  workingDir === '/work/plain' ? (
    <button type="button" disabled={disabled} title={workingDir}>
      Create repository
    </button>
  ) : null
const register = (path: string) =>
  offs.push(
    registerExtFolderAction({
      id: 'ide-create-repository',
      scope: 'ide',
      path,
      render: Action,
    }),
  )

async function openMenu(value: string | null) {
  await act(async () =>
    root.render(
      <TooltipProvider>
        <DirectoryPicker
          value={value}
          onChange={() => {}}
          triggerAppearance="chip"
        />
      </TooltipProvider>,
    ),
  )
  await act(async () =>
    document
      .querySelector<HTMLElement>('[aria-label^="select folder"]')
      ?.click(),
  )
}
const rows = () =>
  [...document.querySelectorAll('[role="dialog"] button')].filter(
    (row) => row.textContent === 'Create repository',
  )

it("a worker's row stands in the folder's menu, for the folder it is about", async () => {
  register('ide/page.js')
  await openMenu('/work/plain')
  expect(rows()).toHaveLength(1)
  expect(rows()[0].getAttribute('title')).toBe('/work/plain')
  await openMenu(null)
  expect(rows()).toHaveLength(0)
})

it('is there once when the worker comes a second time, and goes with it', async () => {
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  register('ide/page.js')
  register('ide/page.js?v=2')
  await openMenu('/work/plain')
  expect(rows()).toHaveLength(1)
  await act(async () => {
    for (const off of offs.splice(0)) off()
  })
  expect(rows()).toHaveLength(0)
})
