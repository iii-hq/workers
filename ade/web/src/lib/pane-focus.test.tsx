// @vitest-environment jsdom

import { act, StrictMode, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TabStrip } from '@/components/workspace/TabStrip'
import {
  clearPaneFocusRequest,
  focusPane,
  requestPaneFocus,
  takePaneFocusRequest,
  usePaneFocus,
} from './pane-focus'

let host: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  clearPaneFocusRequest()
  document.body.replaceChildren()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

function pane(id: string) {
  const el = document.createElement('section')
  el.dataset.workspacePaneId = id
  el.tabIndex = -1
  document.body.append(el)
  return el
}

function mount(parent: HTMLElement) {
  const target = document.createElement('section')
  target.dataset.autofocus = ''
  target.tabIndex = -1
  parent.append(target)
  return target
}

function Restore({ id }: { id: string | null }) {
  usePaneFocus(id, 'workspace')
  return null
}

function restore(id: string | null) {
  act(() =>
    root.render(
      <StrictMode>
        <Restore id={id} />
      </StrictMode>,
    ),
  )
}

describe('pane focus', () => {
  it('waits for the saved layout and restores only the shown panel', async () => {
    const offscreen = mount(pane('left'))
    const focus = vi.spyOn(offscreen, 'focus')
    const shown = pane('right')
    restore(null)
    // The temporary chat takes the caret, then leaves with the local layout.
    const composer = document.createElement('input')
    document.body.append(composer)
    composer.focus()
    composer.remove()
    restore('right')
    const target = mount(shown)
    await Promise.resolve()
    expect(document.activeElement).toBe(target)
    expect(focus).not.toHaveBeenCalled()
  })

  it("leaves what only a click on a page's own tab may focus", async () => {
    const frame = pane('one')
    const file = mount(frame)
    file.dataset.autofocus = 'tab'
    focusPane(frame)
    expect(document.activeElement).toBe(frame)
    // Loaded later, it is no target either.
    const second = mount(frame)
    second.dataset.autofocus = 'tab'
    await Promise.resolve()
    expect(document.activeElement).toBe(frame)
    // A page can say that one element is both.
    file.dataset.autofocus = 'open tab'
    focusPane(frame)
    expect(document.activeElement).toBe(file)
  })

  it('keeps the root until the shown tab gets its target, then lets go', async () => {
    const frame = pane('one')
    const behind = vi.spyOn(mount(frame), 'focus')
    const shown = document.createElement('div')
    shown.dataset.paneTabShown = ''
    frame.append(shown)
    focusPane(frame)
    expect(document.activeElement).toBe(frame)
    const target = mount(shown)
    await Promise.resolve()
    expect(document.activeElement).toBe(target)
    target.remove()
    mount(shown)
    await Promise.resolve()
    expect(document.activeElement).toBe(document.body)
    expect(behind).not.toHaveBeenCalled()
  })

  it.each(['pointerdown', 'keydown', 'wheel', 'touchstart'])(
    'gives up on %s before the page mounts',
    async (type) => {
      const frame = pane('one')
      focusPane(frame)
      frame.dispatchEvent(new Event(type, { bubbles: true }))
      mount(frame)
      await Promise.resolve()
      expect(document.activeElement).toBe(frame)
    },
  )

  it('respects input while the saved layout is loading', () => {
    restore(null)
    window.dispatchEvent(new Event('wheel'))
    mount(pane('one'))
    restore('one')
    expect(document.activeElement).toBe(document.body)
  })

  it('gives a late layout its own target wait', async () => {
    vi.useFakeTimers()
    restore(null)
    vi.advanceTimersByTime(6000)
    const shown = pane('one')
    restore('one')
    vi.advanceTimersByTime(4000)
    const target = mount(shown)
    await Promise.resolve()
    expect(document.activeElement).toBe(target)
  })

  it('stops when focus moves elsewhere, even if it returns to the body', async () => {
    const frame = pane('one')
    focusPane(frame)
    const field = document.createElement('input')
    frame.append(field)
    field.focus()
    field.blur()
    mount(frame)
    await Promise.resolve()
    expect(document.activeElement).toBe(document.body)
  })

  it('follows only the last split pane requested', async () => {
    const left = pane('left')
    const right = pane('right')
    focusPane(left)
    focusPane(right)
    mount(left)
    await Promise.resolve()
    expect(document.activeElement).toBe(right)
    const target = mount(right)
    await Promise.resolve()
    expect(document.activeElement).toBe(target)
  })

  it('drops the old request when the pane changes without input', async () => {
    const left = pane('left')
    const right = pane('right')
    restore('left')
    restore('right')
    mount(left)
    mount(right)
    await Promise.resolve()
    expect(document.activeElement).toBe(document.body)
  })

  it('expires a request for a page with no target', async () => {
    vi.useFakeTimers()
    const frame = pane('one')
    focusPane(frame)
    vi.advanceTimersByTime(5000)
    mount(frame)
    await Promise.resolve()
    expect(document.activeElement).toBe(frame)
  })

  it('cancels a screen request even before its first frame', () => {
    requestPaneFocus('workers')
    window.dispatchEvent(new Event('pointerdown'))
    expect(takePaneFocusRequest(['workers'])).toBeNull()
  })

  it('remembers which chat the page was opened for', () => {
    requestPaneFocus('ext:ide', 'b')
    expect(takePaneFocusRequest(['ext:ide'])).toEqual({
      screen: 'ext:ide',
      forChat: 'b',
    })
  })

  it('honours a command after the palette restores its workspace tab', () => {
    const opener = document.createElement('div')
    opener.dataset.tabId = 'second'
    opener.tabIndex = 0
    document.body.append(opener)
    opener.focus()
    const dialog = document.createElement('div')
    dialog.role = 'dialog'
    document.body.append(dialog)
    mount(dialog).focus()
    requestPaneFocus('workers')
    dialog.remove()
    opener.focus()
    expect(takePaneFocusRequest(['workers'])?.screen).toBe('workers')
  })

  it('leaves Home and End on the focused workspace tab', async () => {
    const frame = pane('one')
    function Tabs() {
      const [active, activate] = useState('middle')
      usePaneFocus('one', active)
      return (
        <TabStrip
          tabs={['first', 'middle', 'last'].map((id) => ({
            id,
            screens: ['workers'],
          }))}
          activeTabId={active}
          extPageTitles={new Map()}
          onActivate={activate}
          onClose={vi.fn()}
          onCreate={vi.fn()}
          onRename={vi.fn()}
          onReorder={vi.fn()}
        />
      )
    }
    act(() => root.render(<Tabs />))
    const tab = (id: string) =>
      host.querySelector<HTMLElement>(`[data-tab-id="${id}"]`)
    act(() => tab('middle')?.focus())
    mount(frame)
    await Promise.resolve()
    expect(document.activeElement).toBe(tab('middle'))
    for (const [key, id] of [
      ['Home', 'first'],
      ['End', 'last'],
    ]) {
      act(() => {
        document.activeElement?.dispatchEvent(
          new KeyboardEvent('keydown', { key, bubbles: true }),
        )
      })
      expect(document.activeElement).toBe(tab(id))
      expect(tab(id)?.getAttribute('aria-selected')).toBe('true')
    }
  })
})
