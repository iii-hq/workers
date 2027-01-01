// @vitest-environment jsdom
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { type FieldChoice, offerForm, usePrivateFields } from './private-form'
import { fillKeptKey } from './store'

vi.mock('./store', () => ({
  fillKeptKey: vi.fn(),
}))

it('retires a choice after typing, closing or leaving the chat', () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const fill = vi.fn(() => false)
  const field = { id: 'key', label: 'API key' }
  const form = { formId: 'payments', title: 'Payments', fields: [field], fill }
  const root = createRoot(document.createElement('div'))
  let choices: readonly FieldChoice[] = []
  function List() {
    const fields = usePrivateFields('chat')
    return createElement('div', {
      ref: () => {
        choices = fields
      },
    })
  }
  vi.mocked(fillKeptKey).mockImplementation((_chat, _id, use) => use('value'))
  let close = offerForm('chat', form)
  try {
    act(() => root.render(createElement(List)))
    const first = choices[0]
    expect(first.direct).toBe(true)
    act(() => {
      close()
      close = offerForm('chat', {
        ...form,
        fields: [{ ...field, filled: true }],
      })
    })
    const second = choices[0]
    expect(second.direct).toBe(false)
    expect(first.use(1)).toBe(false)
    expect(fill).not.toHaveBeenCalled()
    expect(second.use(1)).toBe(false)
    expect(fill).toHaveBeenCalledOnce()
    act(() => close())
    expect(choices).toEqual([])
    expect(second.use(1)).toBe(false)
    expect(fill).toHaveBeenCalledOnce()
  } finally {
    act(() => root.unmount())
    close()
    vi.unstubAllGlobals()
  }
})
