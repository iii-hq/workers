// @vitest-environment jsdom
import { act, useRef, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

vi.mock('@/lib/iii-client', async () => {
  const { client } = await import(
    './projects/add-project/add-project-test-engine'
  )
  return { getIiiClient: async () => client }
})

import { TooltipProvider } from '@/components/shadcn/tooltip'
import { CommandPalette } from './CommandPalette'
import type { AddProjectPageHandle } from './projects/add-project/AddProjectPage'
import { AddProjectPage } from './projects/add-project/AddProjectPage'
import {
  FULL,
  field,
  press,
  row,
  settle,
  spies,
  type,
} from './projects/add-project/add-project-test-world'

const readInventory = async () => ({ workers: [], functions: [], error: null })
const onClose = vi.fn()

/** The palette with its page, as the console puts them together. */
function Palette() {
  const [page, setPage] = useState(false)
  const handle = useRef<AddProjectPageHandle>(null)
  return (
    <TooltipProvider>
      <CommandPalette
        open
        onClose={onClose}
        onOpenWorker={() => {}}
        onOpenFunction={() => {}}
        readInventory={readInventory}
        localEntries={[
          {
            id: 'action:add-project',
            kind: 'action',
            title: 'Add project',
            keepOpen: true,
            run: () => setPage(true),
          },
        ]}
        page={
          page
            ? {
                label: 'Add project',
                onEscape: () => handle.current?.back(),
                content: (
                  <AddProjectPage
                    ref={handle}
                    projects={[]}
                    capabilities={FULL}
                    canBrowse
                    projectsFolder={null}
                    currentProjectCwd={null}
                    captureProjectOpen={() => () => true}
                    {...spies}
                    onExit={() => setPage(false)}
                    onClose={onClose}
                  />
                ),
              }
            : null
        }
      />
    </TooltipProvider>
  )
}

let root: Root
beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  onClose.mockClear()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root.render(<Palette />))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('opens a page in place, and Escape leads back one at a time', async () => {
  await type('add pro')
  await press('Enter')
  await settle(20)
  expect(onClose).not.toHaveBeenCalled()
  expect(document.querySelectorAll('[role="dialog"]')).toHaveLength(1)
  expect(field().placeholder).toBe('Search...')
  expect(document.activeElement).toBe(field())
  await act(async () => row('Git URL')?.click())
  await settle(20)
  await type('acme/web')
  await press('Escape')
  expect(row('Git URL')).toBeDefined()
  await press('Escape')
  // The search again, with what was typed.
  expect(field().value).toBe('add pro')
  expect(document.activeElement).toBe(field())
  expect(onClose).not.toHaveBeenCalled()
  await press('Escape')
  expect(onClose).toHaveBeenCalled()
})
