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
  expect(held.textContent).toBe('heldPaused')
  expect(sent.textContent).toBe('on its wayDelivering')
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

const many = (count: number) =>
  Array.from({ length: count }, (_, i) => ({ id: `${i}`, text: `step ${i}` }))
const texts = () =>
  [...host.querySelectorAll('[data-queued-bubble]')].map((b) => b.textContent)
const press = (name: RegExp) =>
  act(async () =>
    [...host.querySelectorAll('button')]
      .find((item) => name.test(item.textContent ?? ''))
      ?.click(),
  )

it('shows the first of a long queue, and the rest on demand', async () => {
  await show({ rows: many(3) })
  expect(texts()).toHaveLength(3)
  await show({ rows: many(5) })
  expect(texts()).toEqual(['step 0', 'step 1'])
  await press(/Show all 5 queued/)
  expect(texts()).toHaveLength(5)
  await press(/Show fewer/)
  expect(texts()).toHaveLength(2)
})

it('keeps the one that is edited in sight', async () => {
  const rows = many(5).map((row) => ({ ...row, editing: row.id === '4' }))
  await show({ rows })
  expect(texts()).toEqual(['step 0', 'step 1', 'step 4'])
})

it('moves a message by one place, over what is hidden as well', async () => {
  const onMove = vi.fn()
  await show({ rows: many(5), onMove })
  const all = (label: string) => [
    ...host.querySelectorAll<HTMLButtonElement>(`[aria-label="${label}"]`),
  ]
  expect(all('Move up').map((item) => item.disabled)).toEqual([true, false])
  await act(async () => all('Move up')[1].click())
  expect(onMove).toHaveBeenLastCalledWith('1', '0')
  await act(async () => all('Move down')[1].click())
  expect(onMove).toHaveBeenLastCalledWith('1', '3')
  // Where it went is in sight.
  expect(texts()).toHaveLength(5)
  await act(async () => all('Move down')[3].click())
  expect(onMove).toHaveBeenLastCalledWith('3', null)
})

it('drops a dragged message before the one it is over', async () => {
  const onMove = vi.fn()
  await show({ rows: many(3), onMove })
  const items = [...host.querySelectorAll('li')]
  const fire = (target: Element, type: string, clientY = 0) =>
    act(async () => {
      const event = new Event(type, { bubbles: true, cancelable: true })
      Object.assign(event, {
        clientY,
        dataTransfer: { setData() {}, setDragImage() {} },
      })
      target.dispatchEvent(event)
    })
  for (const item of items) {
    item.getBoundingClientRect = () => new DOMRect(0, 0, 100, 40)
  }
  const grip = items[2].querySelector('[data-queued-grip]')
  if (!grip) throw new Error('nothing to drag')
  await fire(grip, 'dragstart')
  await fire(items[0], 'dragover', 5)
  await fire(items[0], 'drop', 5)
  expect(onMove).toHaveBeenCalledExactlyOnceWith('2', '0')
})

it('names the files of a message without words', async () => {
  const file = { id: 'f', name: 'plan.txt', type: 'text/plain', size: 1 }
  await show({ rows: [{ id: 'a', text: '', attachments: [file] }] })
  expect(texts()).toEqual(['plan.txt'])
})
