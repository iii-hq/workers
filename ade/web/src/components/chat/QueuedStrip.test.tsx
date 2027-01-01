// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { QueuedStrip } from './QueuedStrip'

let root: Root

beforeEach(() => {
  vi.clearAllMocks()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

const ROWS = [
  { id: 'a', text: 'Update the docs' },
  { id: 'b', text: 'Open a pull request' },
  { id: 'c', text: 'Write the changelog' },
]
const handlers = { onEdit: vi.fn(), onRemove: vi.fn(), onMove: vi.fn() }

const render = (props: Partial<ComponentProps<typeof QueuedStrip>> = {}) =>
  act(async () =>
    root.render(
      <QueuedStrip
        rows={ROWS}
        draining={false}
        canEdit={() => true}
        canRemove={() => true}
        canMove={() => true}
        hint={null}
        {...handlers}
        {...props}
      />,
    ),
  )

const named = (label: string) => [
  ...document.querySelectorAll<HTMLElement>(`[aria-label="${label}"]`),
]

describe('the queue over the field', () => {
  it('edits the message that is tapped, sends one next and removes one', async () => {
    await render()
    const words = [...document.querySelectorAll('button')].find((el) =>
      el.textContent?.startsWith('Open a pull request'),
    )
    await act(async () => words?.click())
    expect(handlers.onEdit).toHaveBeenCalledExactlyOnceWith('b')

    // The first goes next as it is: only the other two offer it.
    expect(named('Send next')).toHaveLength(2)
    await act(async () => named('Send next')[1].click())
    expect(handlers.onMove).toHaveBeenCalledExactlyOnceWith('c', 'a')
    await act(async () => named('Remove from queue')[0].click())
    expect(handlers.onRemove).toHaveBeenCalledExactlyOnceWith('a')
  })

  it('is one line for one message, with nothing to fold or to reorder', async () => {
    await render({ rows: ROWS.slice(0, 1) })
    expect(named('Hide queued messages')).toHaveLength(0)
    expect(named('Move Update the docs')).toHaveLength(0)
    expect(named('Remove from queue')).toHaveLength(1)
  })

  it('counts the message being edited, last', async () => {
    await render({ rows: ROWS.slice(0, 1), editing: 'Write the changelog' })
    expect(named('Hide queued messages')[0].textContent).toContain('2')
    expect(
      document.querySelector('[data-queued-editing]')?.textContent,
    ).toContain('Editing below')
  })

  it('offers nothing while the messages are delivered', async () => {
    await render({ draining: true })
    expect(named('Remove from queue')).toHaveLength(0)
    expect(named('Move Update the docs')).toHaveLength(0)
    expect(document.body.textContent).toContain('Delivering')
  })

  it('moves one with the arrow keys of its grip', async () => {
    await render()
    await act(async () =>
      named('Move Update the docs')[0].dispatchEvent(
        new KeyboardEvent('keydown', { key: 'End', bubbles: true }),
      ),
    )
    expect(handlers.onMove).toHaveBeenCalledExactlyOnceWith('a', null)
  })

  // Prevents: a call to the harness for every row a finger passes.
  it('asks for one move when the dragged row is let go', async () => {
    await render()
    const order = (item: HTMLElement) =>
      Number(item.style.getPropertyValue('--place'))
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
      function (this: HTMLElement) {
        return new DOMRect(0, order(this) * 50, 300, 50)
      },
    )
    HTMLElement.prototype.setPointerCapture = () => {}
    const grip = named('Move Write the changelog')[0]
    const pointer = (type: string, clientY: number) =>
      act(async () => {
        grip.dispatchEvent(
          new MouseEvent(type, { bubbles: true, button: 0, clientY }),
        )
      })
    await pointer('pointerdown', 125)
    await pointer('pointermove', 70)
    await pointer('pointermove', 10)
    expect(handlers.onMove).not.toHaveBeenCalled()
    await pointer('pointerup', 10)
    expect(handlers.onMove).toHaveBeenCalledExactlyOnceWith('c', 'a')
  })
})
