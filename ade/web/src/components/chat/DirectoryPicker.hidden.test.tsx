// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { DirectoryPicker } from './DirectoryPicker'

vi.mock('@/lib/backend/folders', () => ({
  listSavedFolders: vi.fn().mockResolvedValue([]),
  upsertSavedFolder: vi.fn(),
  deleteSavedFolder: vi.fn(),
}))

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const show = (hidden: boolean) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <DirectoryPicker value={null} onChange={vi.fn()} hidden={hidden} />
      </TooltipProvider>,
    ),
  )
const isOpen = () => document.body.textContent?.includes('Add folder')

// Prevents: a list of folders over a chat that has started, when the message
// went out without a click.
it('closes what it has open when its row is hidden', async () => {
  await show(false)
  await act(async () => document.querySelector('button')?.click())
  expect(isOpen()).toBe(true)
  await show(true)
  await vi.waitFor(() => expect(isOpen()).toBe(false))
  // It doesn't come back by itself with the row.
  await show(false)
  expect(isOpen()).toBe(false)
})
