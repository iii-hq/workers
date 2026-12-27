// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { QueuedStrip, type QueuedStripProps } from './QueuedStrip'

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const show = (props: Partial<QueuedStripProps>) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <QueuedStrip
          rows={[]}
          draining={false}
          canEdit={() => true}
          canRemove={() => true}
          canMove={() => true}
          onEdit={() => {}}
          onRemove={() => {}}
          onMove={() => {}}
          hint={null}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
const button = (label: string) =>
  host.querySelector<HTMLButtonElement>(`li [aria-label="${label}"]`)

it('a held message keeps its actions while others are delivered', async () => {
  await show({
    rows: [
      { id: 'a', text: 'held', held: true },
      { id: 'b', text: 'on its way' },
    ],
    draining: true,
  })
  const [held, sent] = [...host.querySelectorAll('li')]
  expect(held.textContent).toBe('held')
  expect(sent.textContent).toBe('on its wayDelivering')
  expect(host.textContent).toContain('1 paused')
  for (const label of ['Edit', 'Remove from queue']) {
    expect(button(label)?.disabled).toBe(false)
  }
})

it('says nothing of a pause when nothing is held', async () => {
  await show({ rows: [{ id: 'a', text: 'waits' }], onResume: () => {} })
  expect(host.textContent).not.toContain('aused')
  expect(host.textContent).not.toContain('Resume')
})

it('a message open in the message box can only be given up', async () => {
  const onCancelEdit = vi.fn()
  await show({
    rows: [
      { id: 'a', text: 'waits', editing: true },
      { id: 'b', text: 'waits, too' },
    ],
    onCancelEdit,
  })
  const [open, other] = [...host.querySelectorAll('li')]
  expect(open.querySelector('[aria-label="Edit"]')).toBeNull()
  expect(open.querySelector('[aria-label="Remove from queue"]')).toBeNull()
  expect(other.querySelector('[aria-label="Edit"]')).not.toBeNull()
  const cancel = [...open.querySelectorAll('button')].find(
    (item) => item.textContent === 'Cancel',
  )
  await act(async () => cancel?.click())
  expect(onCancelEdit).toHaveBeenCalledOnce()
})
