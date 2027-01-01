// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { LocalServer, type LocalServerStatus } from './LocalServer'

let root: Root
let container: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

async function render(status: LocalServerStatus) {
  const onCheck = vi.fn()
  await act(async () =>
    root.render(
      <LocalServer name="llama.cpp" status={status} onCheck={onCheck} />,
    ),
  )
  return onCheck
}

describe('LocalServer', () => {
  it('says what to start when no server lists a model, and looks again when asked', async () => {
    const onCheck = await render({ checking: false, models: 0 })
    expect(container.textContent).toContain('No models found')
    expect(container.textContent).toContain('Start the llama.cpp server')
    await act(async () => container.querySelector('button')?.click())
    expect(onCheck).toHaveBeenCalledOnce()
  })

  it('holds the button while it checks, and keeps the last error to itself', async () => {
    await render({ checking: true, models: 0, error: 'refused' })
    expect(container.querySelector('button')?.disabled).toBe(true)
    expect(container.querySelector('[role="status"]')?.textContent).toBe(
      'Checking…',
    )
    expect(container.textContent).not.toContain('refused')
  })

  it('counts the models of a server that answers', async () => {
    await render({ checking: false, models: 1 })
    expect(container.textContent).toContain('Running · 1 model')
    expect(container.textContent).not.toContain('Start the')
  })

  it('shows why a check failed', async () => {
    await render({ checking: false, models: 0, error: 'connection refused' })
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(
      'connection refused',
    )
  })
})
