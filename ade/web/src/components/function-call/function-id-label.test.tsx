// @vitest-environment jsdom

/** A worker's own label for its functions, and what stays when it fails. */

import { act, type ComponentType } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { functionCallRenderers } from './renderer-registry'

const FN = 'demo::call'
let root: Root
let host: HTMLElement

function show(label: ComponentType<{ functionId: string }>) {
  const Label = functionCallRenderers([
    {
      scope: 'demo',
      path: 'demo/page.js',
      renderer: {
        id: 'demo/page.js#test',
        isMatch: () => true,
        tryRender: () => null,
        FunctionIdLabel: label,
      },
    },
  ])[0]?.FunctionIdLabel
  if (!Label) throw new Error('the label is gone')
  act(() => root.render(<Label functionId={FN} />))
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

it("draws a worker's label in the worker's own styles", () => {
  show(({ functionId }) => <b>{functionId.split('::')[1]}</b>)
  expect(host.querySelector('[data-iii-ui="demo"] b')?.textContent).toBe('call')
})

it('leaves the plain name when the label fails', () => {
  vi.spyOn(console, 'error').mockImplementation(() => {})
  show(() => {
    throw new Error('no')
  })
  expect(host.textContent).toBe(FN)
})
