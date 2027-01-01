import { createElement } from 'react'
import { renderToString } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import { useSubmit } from '../src/form'

// The console gives the kit; nothing of it is drawn here.
vi.mock('@iii-dev/console-ui', () => ({}))

it('keeps its own submit: a dialog of the field must not send what is written in it', async () => {
  let form: ReturnType<typeof useSubmit> | undefined
  const done = vi.fn()
  const Probe = () => {
    form = useSubmit(done)
    return null
  }
  renderToString(createElement(Probe))
  const event = { preventDefault: vi.fn(), stopPropagation: vi.fn() }
  const what = vi.fn(async () => {})
  await form?.submit(what)(event as never)
  expect([what, done, event.preventDefault, event.stopPropagation].map((f) => f.mock.calls.length)).toEqual([
    1, 1, 1, 1,
  ])
})
