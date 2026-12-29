// @vitest-environment jsdom

import { act, type ReactNode, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { Dialog as PageDialog } from '@/components/ui/Dialog'
import { useReportTypedText } from '@/lib/typed-text'
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogTitle,
  DialogTrigger,
} from './dialog'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const cleanups: Array<() => void> = []
afterEach(() => {
  for (const cleanup of cleanups.splice(0)) cleanup()
})

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 20))
  })

/** A dialog that is open until something closes it. */
async function open(
  children: ReactNode,
  Root: typeof Dialog | typeof PageDialog = Dialog,
  props: { closesWithTypedText?: boolean } = {},
) {
  const closed = vi.fn()
  let reopen = () => {}
  function Form() {
    const [isOpen, setOpen] = useState(true)
    reopen = () => setOpen(true)
    return (
      <Root
        open={isOpen}
        onOpenChange={(next: boolean) => {
          if (!next) closed()
          setOpen(next)
        }}
        {...props}
      >
        <DialogContent>
          <DialogTitle>Add a project</DialogTitle>
          {children}
          <DialogClose>Cancel</DialogClose>
        </DialogContent>
      </Root>
    )
  }
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  act(() => root.render(<Form />))
  cleanups.push(() => {
    act(() => root.unmount())
    container.remove()
  })
  await settle()
  return { closed, reopen: () => act(() => reopen()) }
}

const field = (selector = '[data-field]') => {
  const found = document.querySelector<HTMLInputElement>(selector)
  if (!found) throw new Error(`no ${selector}`)
  return found
}

/** Types as a person does: goes to the field, then changes its text. */
function type(text: string, target: HTMLElement = field()) {
  act(() => {
    target.focus()
    if (target instanceof HTMLInputElement) {
      Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        'value',
      )?.set?.call(target, text)
    } else if (target instanceof HTMLTextAreaElement) {
      Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        'value',
      )?.set?.call(target, text)
    } else target.textContent = text
    target.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

async function clickBeside() {
  const overlay = document.querySelector('[data-slot="dialog-overlay"]')
  if (!overlay) throw new Error('no overlay')
  act(() => {
    for (const name of ['pointerdown', 'mousedown', 'mouseup', 'click'])
      overlay.dispatchEvent(
        new MouseEvent(name, { bubbles: true, cancelable: true, detail: 1 }),
      )
  })
  await settle()
}

async function pressEscape() {
  const event = new KeyboardEvent('keydown', {
    key: 'Escape',
    bubbles: true,
    cancelable: true,
  })
  act(() => {
    ;(document.activeElement ?? document.body).dispatchEvent(event)
  })
  await settle()
  return event
}

const press = async (label: string) => {
  const button = [...document.querySelectorAll('button')].find(
    (candidate) => candidate.textContent === label,
  )
  act(() => button?.click())
  await settle()
}

for (const [name, Root] of [
  ['the console', Dialog],
  ['a worker page', PageDialog],
] as const)
  describe(`a dialog of ${name}`, () => {
    it('closes on a click beside it, and on Escape, while nothing was typed', async () => {
      const first = await open(<input data-field="" />, Root)
      await clickBeside()
      expect(first.closed).toHaveBeenCalledTimes(1)
      first.reopen()
      await settle()
      await pressEscape()
      expect(first.closed).toHaveBeenCalledTimes(2)
    })

    it('keeps typed text from both', async () => {
      const { closed } = await open(<input data-field="" />, Root)
      type('my shop')
      await clickBeside()
      const event = await pressEscape()
      expect(closed).not.toHaveBeenCalled()
      expect(field().value).toBe('my shop')
      // Nothing behind the dialog may take this Escape for itself.
      expect(event.defaultPrevented).toBe(true)
    })

    it('still closes with the X and with Cancel', async () => {
      const { closed, reopen } = await open(<input data-field="" />, Root)
      type('my shop')
      await press('Close')
      expect(closed).toHaveBeenCalledTimes(1)
      reopen()
      await settle()
      type('my shop')
      await press('Cancel')
      expect(closed).toHaveBeenCalledTimes(2)
    })
  })

describe('what counts as typed', () => {
  it('a field filled in from the start does not', async () => {
    const { closed } = await open(
      <input data-field="" defaultValue="my shop" />,
    )
    act(() => field().focus())
    await clickBeside()
    expect(closed).toHaveBeenCalledTimes(1)
  })

  it('text taken back does not', async () => {
    const { closed } = await open(
      <input data-field="" defaultValue="my shop" />,
    )
    type('my shop 2')
    type('my shop')
    await clickBeside()
    expect(closed).toHaveBeenCalledTimes(1)
  })

  it('a text area and an editable text do', async () => {
    const { closed } = await open(
      <>
        <textarea data-field="" />
        <div contentEditable suppressContentEditableWarning tabIndex={-1} />
      </>,
    )
    type('a note', field())
    await clickBeside()
    type('', field())
    type('a note', field('[contenteditable]'))
    await clickBeside()
    expect(closed).not.toHaveBeenCalled()
  })

  it.each([
    ['type="search"', { type: 'search' }],
    ['role="searchbox"', { role: 'searchbox' }],
    ['role="combobox"', { role: 'combobox' }],
    ['inputMode="search"', { inputMode: 'search' as const }],
    ['enterKeyHint="search"', { enterKeyHint: 'search' as const }],
  ])('a search field does not (%s)', async (_, props) => {
    const { closed } = await open(<input data-field="" {...props} />)
    type('shop')
    await pressEscape()
    expect(closed).toHaveBeenCalledTimes(1)
  })

  it('a step that is gone still does', async () => {
    function Steps() {
      const [step, setStep] = useState(1)
      return step === 1 ? (
        <>
          <input data-field="" />
          <button type="button" onClick={() => setStep(2)}>
            Next
          </button>
        </>
      ) : (
        <p>Step two</p>
      )
    }
    const { closed } = await open(<Steps />)
    type('my shop')
    await press('Next')
    await clickBeside()
    expect(closed).not.toHaveBeenCalled()
  })

  it('an editor that reports for itself does, as long as it says so', async () => {
    let report: (changed: boolean) => void = () => {}
    function Editor() {
      report = useReportTypedText()
      return (
        <div data-reports-typed-text="">
          <textarea data-field="" />
        </div>
      )
    }
    const { closed } = await open(<Editor />)
    act(() => report(true))
    await clickBeside()
    expect(closed).not.toHaveBeenCalled()
    act(() => report(false))
    type('its own hidden field')
    await clickBeside()
    expect(closed).toHaveBeenCalledTimes(1)
  })

  it('starts anew when the dialog is opened again', async () => {
    const { closed, reopen } = await open(<input data-field="" />)
    type('my shop')
    await press('Cancel')
    reopen()
    await settle()
    await clickBeside()
    expect(closed).toHaveBeenCalledTimes(2)
  })
})

it('a dialog that opens and closes by itself starts anew as well', async () => {
  const container = document.createElement('div')
  document.body.appendChild(container)
  const root = createRoot(container)
  act(() =>
    root.render(
      <Dialog>
        <DialogTrigger>Open</DialogTrigger>
        <DialogContent>
          <DialogTitle>Add a project</DialogTitle>
          <input data-field="" />
        </DialogContent>
      </Dialog>,
    ),
  )
  cleanups.push(() => {
    act(() => root.unmount())
    container.remove()
  })
  const shown = () => document.querySelector('[data-field]') !== null
  await press('Open')
  type('my shop')
  await clickBeside()
  expect(shown()).toBe(true)
  await press('Close')
  expect(shown()).toBe(false)
  await press('Open')
  await clickBeside()
  expect(shown()).toBe(false)
})

it('a dialog that loses nothing, or asks by itself, closes as before', async () => {
  const { closed } = await open(<input data-field="" />, Dialog, {
    closesWithTypedText: true,
  })
  type('my shop')
  await clickBeside()
  expect(closed).toHaveBeenCalledTimes(1)
})
