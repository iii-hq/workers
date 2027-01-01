// @vitest-environment jsdom
import { act } from 'react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import * as forms from '@/lib/pasted-keys/private-form'
import { fillKeptKey, keepSecret } from '@/lib/pasted-keys/store'
import {
  button,
  expectKept,
  mountPane,
  NPM,
  onSubmit,
  pane,
  paste,
  press,
  render,
  root,
  session,
  setupComposer,
} from './composer-fixture'

setupComposer()
beforeEach(() => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
})
afterEach(() => {
  vi.restoreAllMocks()
})

const use = 'Use in the form'
const key = { id: 'other', label: 'API key' }
const kept = () => document.querySelector<HTMLElement>('[data-kept-key]')
const keep = async () => {
  await render()
  await paste(NPM)
  await press('Keep out of the chat')
}

function card(formId = 'one', worker = 'harness', parent = pane) {
  const scope = parent.appendChild(document.createElement('div'))
  scope.dataset.iiiUi = worker
  const from = scope.appendChild(document.createElement('div'))
  const fill = vi.fn((_field: string, _value: string) => true)
  const announce = (overrides = {}) => {
    const detail = {
      v: 1,
      sessionId: session,
      formId,
      state: 'open',
      title: 'Payments',
      fields: [key],
      fill,
      ...overrides,
    }
    from.dispatchEvent(
      new CustomEvent(forms.FORM_EVENT, { detail, bubbles: true }),
    )
  }
  return { announce, fill, from }
}

it('asks again on keeping a key and mounting the list', async () => {
  const one = card()
  const who = vi.fn(() => one.announce())
  pane.addEventListener(forms.WHO_EVENT, who)
  await render()
  await paste(NPM)
  expect(who).not.toHaveBeenCalled()
  await press('Keep out of the chat')
  expect(who).toHaveBeenCalledOnce()
  expect(kept()?.textContent).toContain(use)
  act(() => keepSecret(session, 'SECOND', 'another value'))
  expect(who).toHaveBeenCalledTimes(2)
  expect(one.fill).not.toHaveBeenCalled()
  await act(async () => root.unmount())
  mountPane()
  const again = card()
  pane.addEventListener(forms.WHO_EVENT, () => again.announce())
  await render()
  expect(kept()?.textContent).toContain(use)
  act(() => again.announce({ state: 'closed' }))
  expect(kept()?.textContent).toContain('Kept out of the chat')
  await press('Remove NPM_TOKEN')
  expect(kept()?.textContent).toContain('SECOND')
  await press('Remove SECOND')
  expect(kept()).toBeNull()
})

it('only hears the harness in its own writable chat', async () => {
  await keep()
  const nested = pane.appendChild(document.createElement('section'))
  nested.dataset.chatSessionId = 'side'
  act(() => {
    card().announce({ sessionId: 'another' })
    card('one', 'other').announce()
    card('one', 'harness', nested).announce()
    card().announce({ fields: [] })
  })
  expect(kept()?.textContent).not.toContain(use)
  const one = card()
  act(() => one.announce())
  expect(kept()?.textContent).toContain(use)
  await render({ keepsKeysOut: false })
  expect(kept()?.textContent).not.toContain(use)
  await render()
  expect(kept()?.textContent).not.toContain(use)
  act(() => one.announce())
  act(() => one.announce({ state: 'closed' }))
  expect(kept()?.textContent).not.toContain(use)
})

it('never fills on a name match, a synthetic click or a detached form', async () => {
  await keep()
  const one = card()
  act(() => one.announce({ fields: [{ id: 'NPM_TOKEN', label: 'NPM_TOKEN' }] }))
  await press(use)
  expect(one.fill).not.toHaveBeenCalled()
  one.from.remove()
  vi.spyOn(forms, 'trustedPress').mockReturnValue(true)
  await press(use)
  expect(one.fill).not.toHaveBeenCalled()
  expectKept('NPM_TOKEN', NPM)
})

it('hands a key to one empty field once, only dropping it on success', async () => {
  await keep()
  const id = Number(kept()?.dataset.keptKey)
  const one = card()
  act(() => one.announce())
  vi.spyOn(forms, 'trustedPress').mockReturnValue(true)
  one.fill.mockReturnValueOnce(false)
  await press(use)
  expect(one.fill).toHaveBeenCalledWith('other', NPM)
  expectKept('NPM_TOKEN', NPM)
  await press(use)
  expect(kept()).toBeNull()
  const again = vi.fn(() => true)
  expect(fillKeptKey(session, id, again)).toBe(false)
  expect(again).not.toHaveBeenCalled()
  expect(onSubmit).not.toHaveBeenCalled()
})

it('offers replacement only through the menu after a field was edited', async () => {
  await keep()
  const one = card()
  act(() => one.announce())
  act(() => one.announce({ fields: [{ ...key, filled: true }] }))
  await press(use)
  expect(document.body.textContent).not.toContain('Replace what you typed')
  const trusted = vi.spyOn(forms, 'trustedPress').mockReturnValue(true)
  await press(use)
  expect(one.fill).not.toHaveBeenCalled()
  trusted.mockReturnValue(false)
  await press(/PaymentsAPI keyReplace what you typed/)
  expect(one.fill).not.toHaveBeenCalled()
  trusted.mockReturnValue(true)
  await press(/PaymentsAPI keyReplace what you typed/)
  expect(one.fill).toHaveBeenCalledWith('other', NPM)
  expect(kept()).toBeNull()
})

it('offers each field with its form title and fills only the choice', async () => {
  await keep()
  const one = card()
  const two = card('two')
  act(() => {
    one.announce()
    two.announce({
      title: 'Deploy',
      fields: [key, { id: 'test', label: 'Test key' }],
    })
  })
  vi.spyOn(forms, 'trustedPress').mockReturnValue(true)
  await press(use)
  expect(button(/PaymentsAPI key/)).toBeDefined()
  expect(button(/DeployAPI key/)).toBeDefined()
  expect(two.fill).not.toHaveBeenCalled()
  await press(/DeployTest key/)
  expect(two.fill).toHaveBeenCalledWith('test', NPM)
  expect(one.fill).not.toHaveBeenCalled()
  expect(kept()).toBeNull()
})
