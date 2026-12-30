// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import {
  loadHiddenModels,
  resetHiddenModelsForTests,
} from '@/lib/hidden-models'
import { ShownModels } from './ShownModels'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

it('hides one model or all of a provider, and leaves the others alone', async () => {
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  localStorage.setItem(
    'iii-chat-hidden-models',
    JSON.stringify({ iii: ['b::1'], codex: ['a::1'], broken: 7 }),
  )
  await act(async () =>
    root.render(
      <ShownModels
        harness="iii"
        options={[
          { id: 'a::1', label: 'One' },
          { id: 'a::2', label: 'Two' },
        ]}
      />,
    ),
  )
  const hidden = () => loadHiddenModels()
  const click = (selector: string) =>
    act(async () => host.querySelector<HTMLElement>(selector)?.click())
  const all = () => host.querySelector<HTMLElement>('button')
  expect(host.textContent).toContain('2 of 2')
  await click('li:nth-child(2) [role="switch"]')
  expect(hidden()).toEqual({ iii: ['b::1', 'a::2'], codex: ['a::1'] })
  expect(host.textContent).toContain('1 of 2')
  await act(async () => all()?.click())
  expect(hidden().iii).toEqual(['b::1', 'a::1', 'a::2'])
  expect(all()?.textContent).toBe('Show all')
  await act(async () => all()?.click())
  expect(hidden().iii).toEqual(['b::1'])
  await act(async () => root.unmount())
  host.remove()
})

it('hides what the filter leaves, and Escape clears the filter first', async () => {
  localStorage.clear()
  resetHiddenModelsForTests()
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  const options = Array.from({ length: 10 }, (_, n) => ({
    id: `a::${n}`,
    label: n < 2 ? `mini ${n}` : `large ${n}`,
  }))
  await act(async () =>
    root.render(<ShownModels harness="iii" options={options} />),
  )
  const input = host.querySelector('input') as HTMLInputElement
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(input, 'mini')
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
  await act(async () => host.querySelector('button')?.click())
  expect(loadHiddenModels()).toEqual({ iii: ['a::0', 'a::1'] })
  const outside = vi.fn()
  document.addEventListener('keydown', outside)
  const pressEscape = () =>
    act(async () => {
      input.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }),
      )
    })
  await pressEscape()
  expect(input.value).toBe('')
  expect(outside).not.toHaveBeenCalled()
  await pressEscape()
  expect(outside).toHaveBeenCalledTimes(1)
  document.removeEventListener('keydown', outside)
  await act(async () => root.unmount())
  host.remove()
})
