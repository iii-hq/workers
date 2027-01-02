// @vitest-environment jsdom

import { act, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { SimApi, Storage } from '../lib/api'
import { StorageDialog } from './Storage'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

vi.mock('@iii-dev/console-ui', () => {
  const Passthrough = ({ children }: { children?: ReactNode }) => <>{children}</>
  return {
    Button: ({ disabled, onClick, children }: ButtonHTMLAttributes<HTMLButtonElement>) => (
      <button type="button" disabled={disabled} onClick={onClick}>
        {children}
      </button>
    ),
    Dialog: ({ open, children }: { open: boolean; children?: ReactNode }) => (open ? children : null),
    DialogContent: Passthrough,
    DialogDescription: Passthrough,
    DialogTitle: Passthrough,
    List: Passthrough,
    ListItem: ({ label, trailing }: { label: ReactNode; trailing: ReactNode }) => (
      <div>
        {label}
        {trailing}
      </div>
    ),
    Skeleton: () => null,
    StatusPanel: ({ headline }: { headline: ReactNode }) => <p>{headline}</p>,
    useConfirm: () => ({ confirm: async () => true, dialog: null }),
  }
})

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  container = document.createElement('div')
  root = createRoot(container)
})
afterEach(() => act(() => root.unmount()))

const show = (api: SimApi, open: boolean) =>
  act(async () => root.render(<StorageDialog api={api} open={open} onOpenChange={() => {}} />))

/** A tenant with one simulator. */
const tenant = (name: string, remove?: () => Promise<void>) => {
  const storage: Storage = {
    devices: [{ udid: name, name, bytes: 1, media_bytes: 0, ours: true }],
    media_bytes: 0,
    media_limit_bytes: 0,
    left_over: { count: 0, bytes: 0 },
  }
  return { storage: async () => storage, remove } as unknown as SimApi
}

it('shows the simulators of its own tenant after a deletion for another one', async () => {
  let deleted = () => {}
  const first = tenant('first phone', () => new Promise<void>((done) => (deleted = done)))
  await show(first, true)
  const button = [...container.querySelectorAll('button')].find((b) => b.textContent === 'Delete')
  await act(async () => button?.click())

  await show(first, false)
  await show(tenant('second phone'), true)
  expect(container.textContent).toContain('second phone')
  await act(async () => deleted())
  expect(container.textContent).toContain('second phone')
  expect(container.textContent).not.toContain('first phone')
})
