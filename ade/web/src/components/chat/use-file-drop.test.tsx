// @vitest-environment jsdom
import { act, useRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'
import { useFileDrop } from './use-file-drop'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

let root: Root | undefined
afterEach(async () => {
  await act(async () => root?.unmount())
  root = undefined
  document.body.replaceChildren()
})

const onFiles = vi.fn()
function Pane({ disabled }: { disabled: boolean }) {
  const anchorRef = useRef<HTMLDivElement>(null)
  useFileDrop({ anchorRef, disabled, onFiles })
  return (
    <section data-chat-session-id="chat">
      <div ref={anchorRef}>
        <textarea />
        <p tabIndex={-1}>said before</p>
      </div>
    </section>
  )
}

/** Pastes into the pane; says what was attached and what the editor got. */
async function paste(
  html: string,
  text: string,
  { disabled = false, into = 'textarea' } = {},
) {
  onFiles.mockClear()
  root ??= createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root?.render(<Pane disabled={disabled} />))
  const field = document.querySelector(into) as HTMLElement
  const editor = vi.fn()
  field.addEventListener('paste', editor, { once: true })
  const files = [new File(['p'], 'image.png', { type: 'image/png' })]
  const data: Record<string, string> = { 'text/plain': text, 'text/html': html }
  const event = Object.assign(
    new Event('paste', { bubbles: true, cancelable: true }),
    { clipboardData: { files, getData: (type: string) => data[type] ?? '' } },
  )
  field.dispatchEvent(event)
  field.removeEventListener('paste', editor)
  return {
    attached: onFiles.mock.calls.length,
    editor: editor.mock.calls.length,
    claimed: event.defaultPrevented,
  }
}

it('leaves the text of a paste to the editor, and attaches a picture of its own', async () => {
  const words = ['<p>Pears</p>', 'Pears'] as const
  expect(await paste(...words)).toEqual({
    attached: 0,
    editor: 1,
    claimed: false,
  })
  expect(await paste('<p>Look <img src="x"></p>', 'Look')).toEqual({
    attached: 1,
    editor: 1,
    claimed: false,
  })
  const image = ['<img src="x">', 'https://a.example/x.png'] as const
  expect(await paste(...image)).toEqual({
    attached: 1,
    editor: 0,
    claimed: true,
  })
  // Nothing is attached to a box that takes nothing now.
  expect(await paste(...image, { disabled: true })).toEqual({
    attached: 0,
    editor: 0,
    claimed: true,
  })
  // Its words stay the field's own.
  expect(
    await paste('<p>Look <img src="x"></p>', 'Look', { disabled: true }),
  ).toEqual({ attached: 0, editor: 1, claimed: false })
})

// Prevents: a paste that does nothing because no field has the focus.
it('attaches the picture when the text has nowhere to go', async () => {
  const words = ['<p>Pears</p>', 'Pears'] as const
  expect(await paste(...words, { into: 'p' })).toEqual({
    attached: 1,
    editor: 0,
    claimed: true,
  })
})
