// @vitest-environment jsdom

import { act, type ReactNode, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  Dialog,
  DialogContent,
  DialogTitle,
  DialogTrigger,
} from '@/components/shadcn/dialog'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { BottomSheet, BottomSheetContent } from '@/components/ui/BottomSheet'
import { ImageViewer } from '@/components/ui/ImageViewer'
import { PageSidebar } from '@/components/ui/PageSidebar'
import { Select } from '@/components/ui/Select'
import { useCloseOnBack } from './use-close-on-back'

const ANDROID =
  'Mozilla/5.0 (Linux; Android 16; Pixel 10) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile Safari/537.36'
const LINUX =
  'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36'

/** The browser's stack of open watchers; the newest takes the next Back. */
let watchers: FakeCloseWatcher[] = []

class FakeCloseWatcher {
  onclose: (() => void) | null = null
  constructor() {
    watchers.push(this)
  }
  destroy() {
    watchers = watchers.filter((watcher) => watcher !== this)
  }
}

let container: HTMLDivElement
let root: Root

function userAgent(value: string) {
  Object.defineProperty(navigator, 'userAgent', { value, configurable: true })
}

async function render(node: ReactNode) {
  await act(async () => root.render(node))
}

/** Presses Back. False when nothing took it and the browser leaves the page. */
async function back(): Promise<boolean> {
  const watcher = watchers.at(-1)
  if (!watcher) return false
  watcher.destroy()
  await act(async () => watcher.onclose?.())
  return true
}

const shown = (selector: string) =>
  document.querySelector(`${selector}[data-open]`) !== null

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('CloseWatcher', FakeCloseWatcher)
  userAgent(ANDROID)
  watchers = []
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
  Reflect.deleteProperty(navigator, 'userAgent')
})

/** A dialog with a menu in it, neither controlled by its caller. */
function MenuInDialog() {
  return (
    <Dialog>
      <DialogTrigger id="open-dialog">Open</DialogTrigger>
      <DialogContent>
        <DialogTitle>Rename</DialogTitle>
        <DropdownMenu>
          <DropdownMenuTrigger id="open-menu">More</DropdownMenuTrigger>
          <DropdownMenuContent>
            <DropdownMenuItem>Archive</DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </DialogContent>
    </Dialog>
  )
}

async function click(id: string) {
  await act(async () => document.getElementById(id)?.click())
}

describe("Android's Back", () => {
  it('leaves the page while nothing is open', async () => {
    await render(<MenuInDialog />)
    expect(await back()).toBe(false)
  })

  it('closes the topmost layer first, then the one below, then leaves', async () => {
    await render(<MenuInDialog />)
    await click('open-dialog')
    await click('open-menu')
    expect(shown('[data-slot="dropdown-menu-content"]')).toBe(true)

    expect(await back()).toBe(true)
    expect(shown('[data-slot="dropdown-menu-content"]')).toBe(false)
    expect(shown('[data-slot="dialog-content"]')).toBe(true)

    expect(await back()).toBe(true)
    expect(shown('[data-slot="dialog-content"]')).toBe(false)
    expect(await back()).toBe(false)
  })

  it('tells the caller of a controlled layer, and closes the picture', async () => {
    const onOpenChange = vi.fn()
    function Picture() {
      const [open, setOpen] = useState(true)
      return (
        <ImageViewer
          open={open}
          onOpenChange={(next) => {
            onOpenChange(next)
            setOpen(next)
          }}
          src={null}
          alt="A chart"
        />
      )
    }
    await render(<Picture />)
    expect(await back()).toBe(true)
    expect(onOpenChange).toHaveBeenCalledExactlyOnceWith(false)
    expect(await back()).toBe(false)
  })

  it('is given back when a layer closes another way or goes away', async () => {
    const close = vi.fn()
    function Layer({ open }: { open: boolean }) {
      useCloseOnBack(open, close)
      return null
    }
    await render(<Layer open />)
    expect(watchers).toHaveLength(1)
    await render(<Layer open={false} />)
    expect(watchers).toHaveLength(0)
    await render(<Layer open />)
    await render(null)
    expect(watchers).toHaveLength(0)
    expect(close).not.toHaveBeenCalled()
  })

  it('is watched again after a touch when a layer refused to close', async () => {
    const ask = vi.fn()
    await render(
      <Dialog open onOpenChange={ask}>
        <DialogContent>
          <DialogTitle>Unsaved changes</DialogTitle>
        </DialogContent>
      </Dialog>,
    )
    expect(await back()).toBe(true)
    expect(ask).toHaveBeenCalledOnce()
    // Two in a row leave: a layer cannot trap anyone.
    expect(await back()).toBe(false)

    window.dispatchEvent(new Event('pointerup'))
    window.dispatchEvent(new Event('pointerup'))
    expect(watchers).toHaveLength(1)
    expect(await back()).toBe(true)
    expect(ask).toHaveBeenCalledTimes(2)
    await render(null)
    window.dispatchEvent(new Event('pointerup'))
    expect(watchers).toHaveLength(0)
  })

  it('stays open where the caller cancels, uncontrolled as well', async () => {
    await render(
      <Dialog defaultOpen onOpenChange={(_, details) => details.cancel()}>
        <DialogContent>
          <DialogTitle>Busy</DialogTitle>
        </DialogContent>
      </Dialog>,
    )
    await back()
    expect(shown('[data-slot="dialog-content"]')).toBe(true)
    window.dispatchEvent(new Event('pointerup'))
    expect(watchers).toHaveLength(1)
  })

  it('takes one Back for each page of a layer', async () => {
    function Pages() {
      const [stack, setStack] = useState(['list', 'model', 'provider'])
      useCloseOnBack(
        stack.length > 1,
        () => setStack((pages) => pages.slice(0, -1)),
        stack.at(-1),
      )
      return <p>{stack.at(-1)}</p>
    }
    await render(<Pages />)
    expect(await back()).toBe(true)
    expect(container.textContent).toBe('model')
    expect(await back()).toBe(true)
    expect(container.textContent).toBe('list')
    expect(await back()).toBe(false)
  })

  it('still goes back a page first when the layer around it is another now', async () => {
    let turn = () => {}
    function Picker() {
      const [page, setPage] = useState('provider')
      const [sheet, setSheet] = useState(false)
      turn = () => setSheet(true)
      useCloseOnBack(
        page !== 'models',
        () => setPage('models'),
        `${page} ${sheet ? 'sheet' : 'menu'}`,
      )
      return (
        <Dialog key={String(sheet)} defaultOpen>
          <DialogContent>
            <DialogTitle>{page}</DialogTitle>
          </DialogContent>
        </Dialog>
      )
    }
    await render(<Picker />)
    await act(async () => turn())
    expect(await back()).toBe(true)
    expect(shown('[data-slot="dialog-content"]')).toBe(true)
    expect(document.body.textContent).toContain('models')
    expect(await back()).toBe(true)
    expect(shown('[data-slot="dialog-content"]')).toBe(false)
  })

  it('is left to the history by a dialog with a route, not by its menus', async () => {
    await render(
      <Dialog open closeOnBack={false}>
        <DialogContent>
          <DialogTitle>Settings</DialogTitle>
          <DropdownMenu>
            <DropdownMenuTrigger id="open-menu">More</DropdownMenuTrigger>
            <DropdownMenuContent>
              <DropdownMenuItem>Reset</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </DialogContent>
      </Dialog>,
    )
    expect(await back()).toBe(false)
    await click('open-menu')
    expect(await back()).toBe(true)
    expect(await back()).toBe(false)
    expect(shown('[data-slot="dialog-content"]')).toBe(true)
  })

  it('returns from a select in a sheet to the sheet', async () => {
    vi.stubGlobal('matchMedia', () => ({
      matches: true,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
    await render(
      <BottomSheet open>
        <BottomSheetContent heading="Options">
          <Select
            aria-label="Example"
            value="one"
            options={[{ value: 'one', label: 'One' }]}
            onChange={() => {}}
          />
        </BottomSheetContent>
      </BottomSheet>,
    )
    const trigger = document.querySelector<HTMLElement>(
      '[aria-label="Example"]',
    )
    await act(async () => trigger?.click())
    expect(trigger?.getAttribute('aria-expanded')).toBe('true')
    await back()
    expect(trigger?.getAttribute('aria-expanded')).toBe('false')
    expect(watchers).toHaveLength(1)
  })

  it("closes the page sidebar's drawer", async () => {
    await render(
      <PageSidebar label="files" narrow narrowMode="drawer">
        file tree
      </PageSidebar>,
    )
    const drawer = () =>
      container.querySelector('[data-drawer]')?.getAttribute('data-drawer')
    await act(async () =>
      container
        .querySelector<HTMLElement>('[aria-label="expand files"]')
        ?.click(),
    )
    expect(drawer()).toBe('open')
    expect(await back()).toBe(true)
    expect(drawer()).toBe('closed')
  })

  it('is not watched on a computer, where the browser sends Escape there', async () => {
    userAgent(LINUX)
    await render(<MenuInDialog />)
    await click('open-dialog')
    expect(shown('[data-slot="dialog-content"]')).toBe(true)
    expect(watchers).toHaveLength(0)
  })

  it('changes nothing in a browser without CloseWatcher', async () => {
    vi.stubGlobal('CloseWatcher', undefined)
    await render(<MenuInDialog />)
    await click('open-dialog')
    expect(shown('[data-slot="dialog-content"]')).toBe(true)
  })
})
