/**
 * Render tests (jsdom): a bundle built from TSX, run by a WebHost in the
 * in-process VM, drawn by HostView into a container. Put
 * `// @vitest-environment jsdom` at the top of the test file.
 */

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { type Env, WebHost, type WebHostOptions } from '../src/host/host'
import { HostView } from '../src/render/view'
import { bundleOf, createInlineVm, settle } from './helpers'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

export interface Rendered {
  host: WebHost
  container: HTMLElement
  /** The element of the node with this testTag (its outer element). */
  byTag(testTag: string): HTMLElement
  /** Waits for the VM and the host to go quiet, inside act(). */
  settle(): Promise<void>
  unmount(): void
}

export async function renderApp(
  source: string,
  options: Partial<WebHostOptions> & { env?: Partial<Env> } = {},
): Promise<Rendered> {
  const bundle = await bundleOf(source)
  const host = new WebHost({ bundle, ns: 'test', vm: createInlineVm, watchdogMs: 0, ...options })
  const container = document.createElement('div')
  container.style.width = '400px'
  container.style.height = '700px'
  document.body.appendChild(container)
  const root = createRoot(container)
  const quiet = () => act(() => settle())
  await act(async () => {
    root.render(<HostView host={host} />)
    host.start()
  })
  await quiet()
  return {
    host,
    container,
    byTag(testTag) {
      const el = container.querySelector<HTMLElement>(`[data-testid="${testTag}"]`)
      if (!el) throw new Error(`no element with testTag ${testTag}`)
      return el
    },
    settle: quiet,
    unmount() {
      act(() => root.unmount())
      host.dispose()
      container.remove()
    },
  }
}
