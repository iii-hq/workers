// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { ReasoningEffortSlider } from './ReasoningEffortSlider'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

it('takes the first level by its dot and by a key while none is chosen', async () => {
  const onChange = vi.fn()
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  const show = (value: string) =>
    act(async () =>
      root.render(
        <ReasoningEffortSlider
          options={[{ effort: 'low' }, { effort: 'high' }]}
          value={value}
          onChange={onChange}
        />,
      ),
    )
  const range = () => {
    const found = host.querySelector<HTMLInputElement>('input[type="range"]')
    if (!found) throw new Error('no slider')
    return found
  }
  const press = (key: string) =>
    act(async () => {
      range().dispatchEvent(
        new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
      )
    })
  await show('')
  // The browser sees no change there: it stands on that dot already.
  await act(async () => range().click())
  await press('ArrowRight')
  expect(onChange.mock.calls).toEqual([['low'], ['low']])
  // Once one is chosen, neither says anything by itself.
  await show('low')
  onChange.mockClear()
  await act(async () => range().click())
  await press('Enter')
  expect(onChange).not.toHaveBeenCalled()
  await act(async () => root.unmount())
  host.remove()
})
