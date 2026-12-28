// @vitest-environment jsdom
/** NativeUiPreview: what its box says to the app that runs in it. */
import { act } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { WebHost } from '../src/host/host'
import { type MountedNativeUi, mountNativeUi, type NativeUiPreviewProps } from '../src/render/preview'
import { bundleOf, createInlineVm, settle } from './helpers'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const SIZE = `
  import { Text, defineApp, iii } from '@iii-dev/native-ui'
  defineApp({ catalog: 5, pages: { root: () => (
    <Text testTag="size">{iii.env.width + ' by ' + iii.env.height + ', ' + iii.env.windowClass}</Text>
  ) } })
`

/** A box of a size the test gives, and what tells that it changed. */
let box = { w: 0, h: 0 }
let resized: () => void = () => {}
let mounted: MountedNativeUi | null = null

function resize(w: number, h: number) {
  box = { w, h }
  resized()
}

async function preview(options: Partial<NativeUiPreviewProps> = {}) {
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockImplementation(() => box.w)
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockImplementation(() => box.h)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(private readonly call: () => void) {}
      observe(el: Element) {
        if (el.classList.contains('nui-preview')) resized = this.call
      }
      unobserve() {}
      disconnect() {}
    },
  )
  const bundle = await bundleOf(SIZE)
  const el = document.body.appendChild(document.createElement('div'))
  await act(async () => {
    mounted = mountNativeUi(el, { bundle, ns: 'test', hostOptions: { vm: createInlineVm, watchdogMs: 0 }, ...options })
  })
  await act(() => settle())
  return {
    host: () => mounted?.host as WebHost,
    said: () => el.querySelector('[data-testid="size"]')?.textContent,
    quiet: async (ms: number) => {
      await act(() => new Promise((done) => setTimeout(done, ms)))
      await act(() => settle())
    },
  }
}

afterEach(() => {
  act(() => mounted?.unmount())
  mounted = null
  resized = () => {}
  document.body.replaceChildren()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

describe('the box of a preview', () => {
  it('is env.width and env.height from the first message, and again where a resize stops', async () => {
    box = { w: 390, h: 844 }
    const p = await preview()
    expect(p.said()).toBe('390 by 844, compact')
    const init = p.host().wire.find((m) => m.dir === 'toVm' && m.text.includes('"width"'))
    expect(init?.text).toContain('"width":390')
    const sent = () => p.host().wire.filter((m) => m.dir === 'toVm' && m.text.includes('"width"')).length
    const before = sent()
    for (let w = 700; w <= 1320; w += 20) resize(w, 860)
    await p.quiet(140)
    expect(p.said()).toBe('1320 by 860, wide')
    expect(sent() - before).toBeLessThanOrEqual(2)
  })

  it('is what the caller says when they do', async () => {
    box = { w: 390, h: 844 }
    const p = await preview({ env: { width: 1100 }, windowClass: 'wide' })
    expect(p.said()).toBe('1100 by 844, wide')
    resize(500, 600)
    await p.quiet(140)
    expect(p.said()).toBe('1100 by 600, wide')
  })

  it('says nothing before it has a size', async () => {
    box = { w: 0, h: 0 }
    const p = await preview()
    expect(p.said()).toBe('0 by 0, compact')
    resize(800, 600)
    await p.quiet(140)
    expect(p.said()).toBe('800 by 600, wide')
  })
})
