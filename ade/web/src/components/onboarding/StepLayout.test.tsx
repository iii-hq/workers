// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { StepLayout } from './parts'
import { type SetupBack, SetupBackContext } from './setup-back'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

let root: Root
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
})

/** The wizard's header, as far as the way back goes. */
function Setup({ step }: { step: React.ReactNode }) {
  const [back, setBack] = useState<SetupBack | null>(null)
  return (
    <>
      <header>
        {back && !back.disabled ? (
          <button type="button" onClick={back.go}>
            Header back
          </button>
        ) : null}
      </header>
      <SetupBackContext.Provider value={setBack}>
        {step}
      </SetupBackContext.Provider>
    </>
  )
}

async function show(step: React.ReactNode) {
  await act(async () => root.render(<Setup step={step} />))
}
const headerBack = () =>
  document.body.querySelector<HTMLButtonElement>('header button')

describe('StepLayout', () => {
  it('gives the phone header the way back out of the step on show', async () => {
    root = createRoot(document.body.appendChild(document.createElement('div')))
    const first = vi.fn()
    const second = vi.fn()
    const step = (onBack?: () => void, busy = false) => (
      <StepLayout onBack={onBack} backDisabled={busy} footer={null}>
        Step
      </StepLayout>
    )

    // The first step has none.
    await show(step())
    expect(headerBack()).toBeNull()

    // A new handler on the same step is the one that runs.
    await show(step(first))
    await show(step(second))
    await act(async () => headerBack()?.click())
    expect(first).not.toHaveBeenCalled()
    expect(second).toHaveBeenCalledOnce()

    // Nothing to leave by while the step is connecting.
    await show(step(second, true))
    expect(headerBack()).toBeNull()

    await show(step(second))
    expect(headerBack()).not.toBeNull()
    await show(null)
    expect(headerBack()).toBeNull()
  })
})
