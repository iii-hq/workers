// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Storage } from '../lib/api'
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

/** Ends the deletion that is under way. */
let deleted = () => {}

/** A worker with one simulator for every tenant, called like the tenant. */
const call = async (fn: string, { tenant }: { tenant: string }) => {
  if (fn.endsWith('::devices::delete')) return new Promise<void>((done) => (deleted = done))
  const storage: Storage = {
    devices: [{ udid: tenant, name: `phone of ${tenant}`, bytes: 1, media_bytes: 0, ours: true }],
    media_bytes: 0,
    media_limit_bytes: 0,
    left_over: { count: 0, bytes: 0 },
  }
  return storage
}
const host = { iii: { call } } as unknown as Host

const show = (tenant: string, open: boolean) =>
  act(async () =>
    root.render(
      <StorageDialog host={host} workers={['ios-simulator']} tenant={tenant} open={open} onOpenChange={() => {}} />,
    ),
  )

it('shows the devices of its own tenant after a deletion for another one', async () => {
  await show('first', true)
  const button = [...container.querySelectorAll('button')].find((b) => b.textContent === 'Delete')
  await act(async () => button?.click())

  await show('first', false)
  await show('second', true)
  expect(container.textContent).toContain('phone of second')
  await act(async () => deleted())
  expect(container.textContent).toContain('phone of second')
  expect(container.textContent).not.toContain('phone of first')
})
