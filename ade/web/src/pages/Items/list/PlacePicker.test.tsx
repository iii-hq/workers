// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { PlacePicker } from './PlacePicker'

it('shows only places that are still there to choose', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  const onChoose = vi.fn()
  const show = (name: string) =>
    act(async () =>
      root.render(
        <PlacePicker
          kind="issue"
          places={[{ host: `${name}.example`, scope: 'quay/tide' }]}
          onChoose={onChoose}
          onBack={() => {}}
        />,
      ),
    )
  const submit = () =>
    host.querySelector<HTMLButtonElement>('button[type=submit]')
  await show('harbor')
  await act(async () =>
    host.querySelector<HTMLElement>('[role=checkbox]')?.click(),
  )
  expect(submit()?.disabled).toBe(false)
  await show('pier')
  expect(submit()?.disabled).toBe(true)
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})
