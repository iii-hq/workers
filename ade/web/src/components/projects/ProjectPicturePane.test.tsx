// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { ProjectIconPickerDialog } from './ProjectIconPickerDialog'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const PNG = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUg=='
const logo = new File(['x'], 'logo.png', { type: 'image/png' })
const read = vi.fn<(file: File) => Promise<string>>()
const onSelect = vi.fn()
let root: Root
let host: HTMLElement

beforeEach(async () => {
  read.mockReset()
  read.mockResolvedValue(PNG)
  onSelect.mockReset()
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  await act(async () =>
    root.render(
      <TooltipProvider delay={0}>
        <ProjectIconPickerDialog
          project={{ id: 'prj_1', name: 'acme', color: 'blue', folders: [] }}
          kinds={['symbol', 'picture']}
          open
          onOpenChange={() => {}}
          onSelect={onSelect}
          readPicture={read}
        />
      </TooltipProvider>,
    ),
  )
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

const button = (text: string) =>
  [...document.querySelectorAll('button')].find(
    (b) => b.textContent === text,
  ) as HTMLButtonElement
const click = (text: string) => act(async () => button(text).click())
const pane = () => button('Choose a file').parentElement as HTMLElement
const title = () =>
  document.querySelector('[data-slot="dialog-title"]') as HTMLElement
const alert = () => document.querySelector('[role="alert"]')?.textContent

/** jsdom has neither a DragEvent nor a ClipboardEvent with data. */
async function send(
  target: EventTarget,
  type: string,
  data: { types?: string[]; files?: File[] },
) {
  const event = new Event(type, { bubbles: true, cancelable: true })
  const transfer = { types: ['Files'], files: [], dropEffect: 'move', ...data }
  Object.defineProperty(
    event,
    type === 'paste' ? 'clipboardData' : 'dataTransfer',
    { value: transfer },
  )
  await act(async () => {
    target.dispatchEvent(event)
  })
  return { taken: event.defaultPrevented, effect: transfer.dropEffect }
}

describe('the Picture tab', () => {
  it('takes a dropped file, and shows while one is over it', async () => {
    await click('Picture')
    const inner = button('Choose a file')
    await send(pane(), 'dragenter', {})
    // Onto the button in it: enters the one before it leaves the other.
    await send(inner, 'dragenter', {})
    await send(pane(), 'dragleave', {})
    expect(pane().dataset.dragging).toBe('true')
    expect(pane().textContent).toContain('Let go to use it')
    expect(await send(inner, 'dragover', {})).toEqual({
      taken: true,
      effect: 'copy',
    })
    await send(inner, 'dragleave', {})
    expect(pane().dataset.dragging).toBeUndefined()

    await send(pane(), 'dragenter', {})
    expect((await send(inner, 'drop', { files: [logo] })).taken).toBe(true)
    expect(pane().dataset.dragging).toBeUndefined()
    expect(read.mock.calls).toEqual([[logo]])
    await click('Use icon')
    expect(onSelect).toHaveBeenCalledWith({ kind: 'picture', data: PNG })
  })

  it('takes a pasted picture wherever the focus is, and leaves text alone', async () => {
    await click('Picture')
    const text = { types: ['text/plain'] }
    expect((await send(title(), 'paste', text)).taken).toBe(false)
    expect(read).not.toHaveBeenCalled()
    expect((await send(title(), 'paste', { files: [logo] })).taken).toBe(true)
    expect((await send(pane(), 'paste', { files: [logo] })).taken).toBe(true)
    expect(read.mock.calls).toEqual([[logo], [logo]])
    expect(button('Use icon').disabled).toBe(false)
  })

  it("says what is wrong with a file in the button's words", async () => {
    await click('Picture')
    read.mockRejectedValueOnce(new Error('Choose a PNG, JPEG, WebP or SVG.'))
    await send(pane(), 'drop', { files: [new File(['x'], 'notes.txt')] })
    expect(alert()).toBe('Choose a PNG, JPEG, WebP or SVG.')
    await send(pane(), 'paste', { files: [logo] })
    expect(alert()).toBeUndefined()
  })

  it('uses the last of two, however long the first takes', async () => {
    await click('Picture')
    let first: (data: string) => void = () => {}
    read.mockReturnValueOnce(
      new Promise((resolve) => {
        first = resolve
      }),
    )
    await send(pane(), 'drop', { files: [logo] })
    await send(pane(), 'paste', { files: [logo] })
    await act(async () => first('data:image/png;base64,AAAA'))
    await click('Use icon')
    expect(onSelect).toHaveBeenCalledWith({ kind: 'picture', data: PNG })
  })
})

describe('the rest of the dialog', () => {
  it('ignores a file, which the browser would open', async () => {
    for (const tab of ['Symbols', 'Picture']) {
      await click(tab)
      for (const place of [title(), document.body]) {
        const over = await send(place, 'dragover', {})
        expect(over).toEqual({ taken: true, effect: 'none' })
        const drop = await send(place, 'drop', { files: [logo] })
        expect(drop.taken).toBe(true)
      }
    }
    // Words dragged around are nobody's business here.
    const words = await send(title(), 'dragover', { types: ['text/plain'] })
    expect(words).toEqual({ taken: false, effect: 'move' })
    expect(read).not.toHaveBeenCalled()
  })

  it('takes a paste only while the Picture tab is open', async () => {
    await send(title(), 'paste', { files: [logo] })
    await click('Picture')
    await click('Symbols')
    expect((await send(title(), 'paste', { files: [logo] })).taken).toBe(false)
    expect(read).not.toHaveBeenCalled()
  })
})
