// The Add a project sheet is modal: focus goes into it, Tab stays inside, Escape closes it from anywhere in it, and
// focus returns to what opened it. Once something was typed, a click beside it and Escape leave it open; Close doesn't.
import { act, useState } from 'react'
import { describe, expect, it } from 'vitest'
import { AddPage } from '../AddParts'
import { click, el, flush, root, usePage } from './util'

usePage()

function Host() {
  const [open, setOpen] = useState(false)
  return (
    <>
      <button type="button" id="opener" onClick={() => setOpen(true)}>
        Add
      </button>
      {open ? (
        <AddPage step={1} narrow={false} onClose={() => setOpen(false)} title="Add a project">
          <input aria-label="Folder" />
          <button type="button" id="last">
            Next
          </button>
        </AddPage>
      ) : null}
    </>
  )
}

const press = async (from: Element, key: string, shiftKey = false) => {
  const e = new KeyboardEvent('keydown', { key, shiftKey, bubbles: true, cancelable: true })
  await act(async () => void from.dispatchEvent(e))
  return e
}

describe('the Add a project sheet', () => {
  it('takes focus on its heading, keeps Tab inside, closes on Escape from a field and gives focus back', async () => {
    await act(async () => root.render(<Host />))
    const opener = el.querySelector('#opener') as HTMLElement
    await act(async () => opener.focus())
    await click(opener)
    await flush()
    const heading = el.querySelector('h1') as HTMLElement
    expect(document.activeElement).toBe(heading)
    // Tab from the last control wraps to the first; Shift+Tab from the heading wraps to the last.
    const last = el.querySelector('#last') as HTMLElement
    await act(async () => last.focus())
    expect((await press(last, 'Tab')).defaultPrevented).toBe(true)
    expect(el.querySelector('[role=dialog]')?.contains(document.activeElement)).toBe(true)
    await act(async () => heading.focus())
    expect((await press(heading, 'Tab', true)).defaultPrevented).toBe(true)
    expect(document.activeElement).toBe(last)
    // Escape from a field inside closes it, and the opener has focus again.
    await press(el.querySelector('input') as Element, 'Escape')
    await flush()
    expect(el.querySelector('[role=dialog]')).toBeNull()
    expect(document.activeElement).toBe(opener)
  })

  it('keeps what was typed from a click beside it and from Escape, but not from Close', async () => {
    await act(async () => root.render(<Host />))
    const open = async () => {
      await click(el.querySelector('#opener') as HTMLElement)
      await flush()
    }
    const sheet = () => el.querySelector('[role=dialog]')
    const scrim = () => el.querySelector('.iii-cloud-sheetscrim') as HTMLElement
    await open()
    await click(scrim())
    await flush()
    expect(sheet()).toBeNull()

    await open()
    const folder = el.querySelector('input') as HTMLInputElement
    await act(async () => {
      folder.focus()
      folder.value = '~/shop'
      folder.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await click(scrim())
    await press(folder, 'Escape')
    await flush()
    expect(sheet()).not.toBeNull()
    expect(folder.value).toBe('~/shop')
    await click(el.querySelector('[aria-label="Close"]') as HTMLElement)
    await flush()
    expect(sheet()).toBeNull()

    // Opened again, it starts anew.
    await open()
    await click(scrim())
    await flush()
    expect(sheet()).toBeNull()
  })
})
