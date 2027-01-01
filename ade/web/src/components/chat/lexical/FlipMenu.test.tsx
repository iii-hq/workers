// @vitest-environment jsdom
import { MenuOption } from '@lexical/react/LexicalTypeaheadMenuPlugin'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { FlipMenu } from './FlipMenu'

let root: Root
let anchor: HTMLElement
let frame: HTMLElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  document.body.innerHTML =
    '<div data-composer-queue></div><div class="composer-shell"><div id="card"></div></div><div id="anchor"></div>'
  frame = document.querySelector('#card') as HTMLElement
  anchor = document.querySelector('#anchor') as HTMLElement
  root = createRoot(anchor)
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const place = (selector: string, top: number, height: number) => {
  const node = document.querySelector(selector) as HTMLElement
  node.getBoundingClientRect = () => new DOMRect(12, top, 366, height)
}

async function open(visible: { offsetTop: number; height: number }) {
  vi.stubGlobal(
    'visualViewport',
    Object.assign(new EventTarget(), visible) as unknown as VisualViewport,
  )
  await act(async () =>
    root.render(
      <FlipMenu
        anchorEl={anchor}
        frameEl={frame}
        options={[new MenuOption('a')]}
        selectedIndex={0}
        selectOptionAndCleanUp={() => {}}
        setHighlightedIndex={() => {}}
        getOptionKey={(option) => option.key}
        renderOption={() => 'a'}
      />,
    ),
  )
  const menu = anchor.querySelector<HTMLElement>('[data-composer-menu]')
  return {
    maxHeight: Number.parseInt(menu?.style.maxHeight ?? '', 10),
    transform: anchor.style.transform,
  }
}

it('stands over the queue, no taller than what the keyboard leaves', async () => {
  place('[data-composer-queue]', 300, 90)
  place('.composer-shell', 398, 90)
  place('#card', 398, 90)
  const menu = await open({ offsetTop: 100, height: 400 })
  // From 8px under the visible top (108) to 8px over the queue (292).
  expect(menu.maxHeight).toBe(184)
  expect(menu.transform).toBe('translate(12px, 292px)')
})

it('opens under the field where there is more room, never past the keyboard', async () => {
  place('[data-composer-queue]', 20, 0)
  place('.composer-shell', 20, 90)
  place('#card', 20, 90)
  const menu = await open({ offsetTop: 0, height: 260 })
  // From 8px under the field (118) to 8px over the keyboard (252).
  expect(menu.maxHeight).toBe(134)
  expect(menu.transform).toBe('translate(12px, 118px)')
})
