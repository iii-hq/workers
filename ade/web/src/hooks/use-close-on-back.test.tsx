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
import { ImageViewer } from '@/components/ui/ImageViewer'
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
