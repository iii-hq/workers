// @vitest-environment jsdom

import { act, type ComponentProps, createRef, StrictMode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  createKeyDispatcher,
  type KeybindingHandlers,
} from '@/hooks/use-keybindings'
import { isConsoleShortcut } from './console-keys'
import type { TerminalFiles } from './file-links'
import { SharedTerminal, type SharedTerminalHandle } from './SharedTerminal'
import {
  GhosttyTerminalSurface,
  type GhosttyTerminalSurfaceOptions,
} from './src/surface'
import { parseComputedColor } from './theme'
import type { XtermFallbackOptions } from './xterm-fallback'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

/* The real fallback is driven in xterm-fallback.test.ts with the real xterm;
   here it stands in, so the component's wiring to it is what the test sees. */
interface FakeBackend {
  write: ReturnType<typeof vi.fn>
  setGrid: ReturnType<typeof vi.fn>
  focus: ReturnType<typeof vi.fn>
  press: ReturnType<typeof vi.fn>
  commit: ReturnType<typeof vi.fn>
  paste: ReturnType<typeof vi.fn>
  setTheme: ReturnType<typeof vi.fn>
  setFont: ReturnType<typeof vi.fn>
  reset: ReturnType<typeof vi.fn>
  scrollToBottom: ReturnType<typeof vi.fn>
  isAtBottom: ReturnType<typeof vi.fn>
  getSelection: ReturnType<typeof vi.fn>
  dispose: ReturnType<typeof vi.fn>
}
const fallback = vi.hoisted(() => ({
  create: vi.fn<(host: HTMLElement, options: unknown) => void>(),
  options: null as XtermFallbackOptions | null,
  backend: null as unknown as FakeBackend,
}))
vi.mock('./xterm-fallback', () => ({
  createXtermFallback: (host: HTMLElement, options: XtermFallbackOptions) => {
    fallback.options = options
    fallback.backend = {
      write: vi.fn(),
      setGrid: vi.fn(),
      focus: vi.fn(),
      press: vi.fn(),
      commit: vi.fn(),
      paste: vi.fn(),
      setTheme: vi.fn(),
      setFont: vi.fn(),
      reset: vi.fn(),
      scrollToBottom: vi.fn(),
      isAtBottom: vi.fn(() => true),
      getSelection: vi.fn(() => ''),
      dispose: vi.fn(),
    }
    fallback.create(host, options)
    return fallback.backend
  },
}))

/** Let the dynamic `import('./xterm-fallback')` and its `then` settle. */
const settle = () => act(async () => {})

/* jsdom has no canvas, so the surface is a stand-in here; src/surface.test.ts
   runs the real one with the real engine. */
interface FakeSurface {
  options: GhosttyTerminalSurfaceOptions
  write: ReturnType<typeof vi.fn>
  setSharedGrid: ReturnType<typeof vi.fn>
  focus: ReturnType<typeof vi.fn>
  pressKey: ReturnType<typeof vi.fn>
  commitComposition: ReturnType<typeof vi.fn>
  pasteFromClipboard: ReturnType<typeof vi.fn>
  dispose: ReturnType<typeof vi.fn>
  setTheme: ReturnType<typeof vi.fn>
  setFont: ReturnType<typeof vi.fn>
  resetAndWrite: ReturnType<typeof vi.fn>
  findMatches: ReturnType<typeof vi.fn>
  revealMatch: ReturnType<typeof vi.fn>
  clearSelection: ReturnType<typeof vi.fn>
  clearFindCache: ReturnType<typeof vi.fn>
  scrollToBottom: ReturnType<typeof vi.fn>
  isAtBottom: ReturnType<typeof vi.fn>
  getSelection: ReturnType<typeof vi.fn>
  ready: () => Promise<void>
  fail: (error: Error) => Promise<void>
}

let surfaces: FakeSurface[]
let root: Root
let container: HTMLElement
const onError = vi.fn()
const onResize = vi.fn()

beforeEach(() => {
  surfaces = []
  vi.spyOn(GhosttyTerminalSurface, 'create').mockImplementation(
    (_mount, options) => {
      let resolve!: (surface: GhosttyTerminalSurface) => void
      let reject!: (error: Error) => void
      const started = new Promise<GhosttyTerminalSurface>((done, failed) => {
        resolve = done
        reject = failed
      })
      const surface = {
        options,
        write: vi.fn(),
        setSharedGrid: vi.fn(),
        focus: vi.fn(),
        pressKey: vi.fn(),
        commitComposition: vi.fn(),
        pasteFromClipboard: vi.fn(),
        dispose: vi.fn(),
        setTheme: vi.fn(),
        setFont: vi.fn(async () => {}),
        resetAndWrite: vi.fn(),
        findMatches: vi.fn(() => []),
        revealMatch: vi.fn(),
        clearSelection: vi.fn(),
        clearFindCache: vi.fn(),
        scrollToBottom: vi.fn(),
        isAtBottom: vi.fn(() => true),
        getSelection: vi.fn(() => ''),
        ready: () =>
          act(async () =>
            resolve(surface as unknown as GhosttyTerminalSurface),
          ),
        fail: (error: Error) => act(async () => reject(error)),
      }
      surfaces.push(surface)
      return started
    },
  )
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  fallback.create.mockReset()
  fallback.options = null
  fallback.backend = null as unknown as FakeBackend
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  onError.mockReset()
  onResize.mockReset()
})

function mount(
  strict = false,
  files?: TerminalFiles,
  props: Partial<ComponentProps<typeof SharedTerminal>> = {},
): SharedTerminalHandle {
  const ref = createRef<SharedTerminalHandle>()
  const terminal = (
    <SharedTerminal
      ref={ref}
      onError={onError}
      onResize={onResize}
      files={files}
      {...props}
    />
  )
  act(() =>
    root.render(strict ? <StrictMode>{terminal}</StrictMode> : terminal),
  )
  if (!ref.current) throw new Error('no handle')
  return ref.current
}

describe('SharedTerminal', () => {
  it('keeps output, size and focus until the engine is there', async () => {
    const terminal = mount()
    // "é" split over two writes.
    terminal.write(new Uint8Array([0x61, 0xc3]))
    terminal.write(new Uint8Array([0xa9]))
    terminal.resize(80, 24)
    terminal.focus()
    await surfaces[0].ready()
    expect(surfaces[0].write.mock.calls.flat().join('')).toBe('aé')
    expect(surfaces[0].setSharedGrid).toHaveBeenCalledWith({
      cols: 80,
      rows: 24,
    })
    expect(surfaces[0].focus).toHaveBeenCalledOnce()
    terminal.write('later')
    expect(surfaces[0].write).toHaveBeenLastCalledWith('later')
  })

  it('answers no query in replayed output, kept or new, and the next live one', async () => {
    const terminal = mount()
    const sent: string[] = []
    terminal.onData((data) => sent.push(new TextDecoder().decode(data)))
    // Each write asks something, and the engine answers while it writes.
    surfaces[0].write.mockImplementation((text: string) =>
      surfaces[0].options.onReply(`answer to ${text}`),
    )
    terminal.write('old', { replayed: true })
    await surfaces[0].ready()
    terminal.write('live')
    terminal.write('old again', { replayed: true })
    terminal.write('live again')
    expect(sent).toEqual(['answer to live', 'answer to live again'])
  })

  it('hands its answers to who asks for them, apart from what is typed', async () => {
    const text = (data: Uint8Array) => new TextDecoder().decode(data)
    const replies: string[] = []
    const terminal = mount(false, undefined, {
      onReply: (data, asked) => replies.push(`${text(data)} ${asked}`),
    })
    const sent: string[] = []
    terminal.onData((data) => sent.push(text(data)))
    await surfaces[0].ready()
    surfaces[0].write.mockImplementation(() =>
      surfaces[0].options.onReply('\u001b[1;1R'),
    )
    terminal.write('a question')
    // A new size, which the program wants to hear of.
    surfaces[0].options.onReply('\u001b[48;24;80t')
    surfaces[0].options.onData('a')
    expect(replies).toEqual(['\u001b[1;1R true', '\u001b[48;24;80t false'])
    expect(sent).toEqual(['a'])
  })

  it('types nothing and takes no key once it is read-only', async () => {
    const terminal = mount(false, undefined, { readOnly: true })
    const sent = vi.fn()
    terminal.onData(sent)
    await surfaces[0].ready()
    surfaces[0].options.onData('a')
    surfaces[0].options.onBinary('\u00e9')
    expect(sent).not.toHaveBeenCalled()
    const { beforeKey } = surfaces[0].options
    expect(beforeKey?.(new KeyboardEvent('keydown', { key: 'Tab' }))).toBe(
      false,
    )
  })

  it('hands a web link to a page that asks for it, and opens nothing', async () => {
    const open = vi.spyOn(window, 'open').mockReturnValue(null)
    const onLink = vi.fn()
    mount(false, undefined, { onLink })
    await surfaces[0].ready()
    const { onLinkActivate } = surfaces[0].options
    onLinkActivate('javascript:alert(1)', new MouseEvent('click'))
    expect(onLink).not.toHaveBeenCalled()
    onLinkActivate('https://example.com/a', new MouseEvent('click'))
    expect(onLink).toHaveBeenCalledExactlyOnceWith('https://example.com/a')
    expect(open).not.toHaveBeenCalled()
  })

  it('pastes and presses once it has an engine, after the word held back', async () => {
    const terminal = mount()
    expect(terminal.paste('lost')).toBe(false)
    await surfaces[0].ready()
    expect(terminal.paste('sk-key')).toBe(true)
    const [read] = surfaces[0].pasteFromClipboard.mock.lastCall ?? []
    expect(await read()).toBe('sk-key')
    terminal.press({ key: 'Enter', code: 'Enter' })
    expect(surfaces[0].pressKey).toHaveBeenCalledOnce()
    expect(surfaces[0].commitComposition).toHaveBeenCalledTimes(2)
  })

  it('sends typed text as UTF-8 and binary reports byte for byte', async () => {
    const terminal = mount()
    const sent: number[][] = []
    const stop = terminal.onData((data) => sent.push([...data]))
    await surfaces[0].ready()
    surfaces[0].options.onData('é')
    surfaces[0].options.onBinary('\u00e9')
    stop()
    surfaces[0].options.onData('x')
    expect(sent).toEqual([[0xc3, 0xa9], [0xe9]])
  })

  it('opens http and https links and no other scheme', async () => {
    const open = vi.spyOn(window, 'open').mockReturnValue(null)
    mount()
    const { canActivateLink, onLinkActivate } = surfaces[0].options
    const click = new MouseEvent('pointerup')
    for (const text of [
      'javascript:alert(1)',
      ' javascript:https://example.com',
      'java\tscript:alert(1)',
      'data:text/html,https://example.com',
      'file:///etc/passwd',
      'vscode://file/x',
      'mailto:a@example.com',
      '//example.com',
      'src/main.ts:3',
      'https://',
    ]) {
      expect(canActivateLink?.(text), text).toBe(false)
      onLinkActivate(text, click)
    }
    expect(open).not.toHaveBeenCalled()
    for (const text of ['http://example.com/', 'HTTPS://example.com/a?b#c']) {
      expect(canActivateLink?.(text)).toBe(true)
      expect(open).not.toHaveBeenCalled()
      onLinkActivate(text, click)
      expect(open).toHaveBeenCalledWith(
        new URL(text).href,
        '_blank',
        'noopener,noreferrer',
      )
      open.mockClear()
    }
  })

  it('hands a clicked file to the page, and never to the browser', async () => {
    const open = vi.spyOn(window, 'open').mockReturnValue(null)
    const files = {
      folder: '/repo',
      exists: vi.fn(async (path: string) => path === '/repo/a.ts'),
      open: vi.fn(),
    }
    const handle = mount(false, files)
    await surfaces[0].ready()
    const options = surfaces[0].options
    handle.write('a.ts:3 gone.ts file:///etc/passwd\r\n')
    // Printed, and that is all.
    expect(files.exists).not.toHaveBeenCalled()
    expect(options.canActivateLink?.('a.ts:3')).toBe(false)
    expect(await options.validateLink?.('a.ts:3')).toBe(true)
    expect(await options.validateLink?.('gone.ts')).toBe(false)
    const click = new MouseEvent('pointerup')
    options.onLinkActivate('a.ts:3', click)
    options.onLinkActivate('file:///etc/passwd', click)
    expect(files.open.mock.calls).toEqual([
      [{ path: '/repo/a.ts', line: 3 }],
      [{ path: '/etc/passwd' }],
    ])
    expect(open).not.toHaveBeenCalled()
  })

  it('asks the page it has now, and is not built anew for it', async () => {
    const files = () => ({
      folder: '/repo',
      exists: vi.fn(async () => true),
      open: vi.fn(),
    })
    const [first, second] = [files(), files()]
    mount(false, first)
    await surfaces[0].ready()
    mount(false, second)
    expect(surfaces).toHaveLength(1)
    await surfaces[0].options.validateLink?.('a.ts')
    expect(first.exists).not.toHaveBeenCalled()
    expect(second.exists).toHaveBeenCalledOnce()
  })

  it('has the colours of the page, or is dark in each theme', () => {
    const colours = () =>
      container.querySelector('[data-terminal]')?.className ?? ''
    mount()
    expect(colours()).toContain('bg-bg text-ink')
    mount(false, undefined, { dark: true })
    expect(colours()).toContain('bg-terminal text-terminal-ink')
    expect(colours()).not.toContain('bg-bg')
  })

  it('looks after no paths for a page that opens none', () => {
    mount()
    expect(surfaces[0].options.validateLink).toBeUndefined()
    expect(surfaces[0].options.onLinkHover).toBeUndefined()
  })

  it('refuses a failed download of the engine', async () => {
    mount()
    const { loadAsset } = surfaces[0].options
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response('not found', { status: 404 })),
    )
    await expect(loadAsset('ghostty-vt.wasm')).rejects.toThrow(
      'Unable to load ghostty-vt.wasm (404)',
    )
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response('ok')),
    )
    expect((await loadAsset('ghostty-write-pty.wasm')).byteLength).toBe(2)
  })

  it('falls back to xterm when the engine does not start', async () => {
    const terminal = mount()
    terminal.write('before')
    terminal.resize(40, 12)
    const error = new Error('no WebAssembly')
    await surfaces[0].fail(error)
    await settle()
    expect(onError).toHaveBeenCalledExactlyOnceWith(error)
    expect(fallback.create).toHaveBeenCalledOnce()
    // The output, size and routing kept before a backend existed move across.
    expect(fallback.backend.setGrid).toHaveBeenCalledWith({
      cols: 40,
      rows: 12,
    })
    expect(fallback.backend.write).toHaveBeenCalledWith('before', false)
    terminal.write('after')
    expect(fallback.backend.write).toHaveBeenLastCalledWith('after', false)
  })

  it('starts the fallback in an empty element, not below the canvas', async () => {
    vi.mocked(GhosttyTerminalSurface.create).mockRestore()
    // jsdom has no canvas either: the real engine stops there, its elements drawn.
    fallback.create.mockImplementation((host) => {
      expect(host.childElementCount).toBe(0)
    })
    mount()
    await settle()
    await settle()
    expect(onError).toHaveBeenCalledOnce()
    expect(fallback.create).toHaveBeenCalledOnce()
  })

  it('hands the fallback what the engine choked on', async () => {
    const terminal = mount()
    terminal.write('kept')
    surfaces[0].write.mockImplementation(() => {
      throw new WebAssembly.RuntimeError('unreachable')
    })
    await surfaces[0].ready()
    await settle()
    expect(surfaces[0].dispose).toHaveBeenCalledOnce()
    expect(fallback.backend.write).toHaveBeenCalledExactlyOnceWith(
      'kept',
      false,
    )
  })

  it('throws when the engine breaks later, so that the page can replay', async () => {
    const terminal = mount()
    await surfaces[0].ready()
    const trap = new WebAssembly.RuntimeError('unreachable')
    surfaces[0].write.mockImplementation(() => {
      throw trap
    })
    // Taking a broken engine down can break too.
    surfaces[0].dispose.mockImplementation(() => {
      throw new WebAssembly.RuntimeError('memory access out of bounds')
    })
    // `act` throws what a root would report as uncaught.
    expect(() => act(() => terminal.write('x'))).toThrow(trap)
  })

  it('does not take the focus back from where the user has put it', async () => {
    const composer = document.createElement('textarea')
    document.body.append(composer)
    const terminal = mount()
    terminal.focus()
    composer.focus()
    await surfaces[0].ready()
    expect(surfaces[0].focus).not.toHaveBeenCalled()
    composer.remove()
  })

  it('shows what is typed, and does not move for an answer to a program', async () => {
    mount()
    await surfaces[0].ready()
    surfaces[0].isAtBottom.mockReturnValue(false)
    surfaces[0].options.onReply('\u001b[1;1R')
    // A program that asks for it is told of the focus: nobody has typed that.
    surfaces[0].options.onData('\u001b[I')
    surfaces[0].options.onData('\u001b[O')
    expect(surfaces[0].scrollToBottom).not.toHaveBeenCalled()
    surfaces[0].options.onData('l')
    expect(surfaces[0].scrollToBottom).toHaveBeenCalledOnce()
  })

  it('throws when the engine breaks while the screen is cleared', async () => {
    const terminal = mount()
    await surfaces[0].ready()
    const trap = new WebAssembly.RuntimeError('unreachable')
    surfaces[0].resetAndWrite.mockImplementation(() => {
      throw trap
    })
    expect(() => act(() => terminal.reset())).toThrow(trap)
  })

  it('leaves the console only shortcuts that it takes from a terminal', () => {
    // What the dispatcher runs for a key pressed in the terminal's own field.
    const field = document.body.appendChild(document.createElement('textarea'))
    const run = vi.fn()
    const left = (
      platform: 'mac' | 'other',
      key: string,
      held: KeyboardEventInit,
    ) => {
      const dispatcher = createKeyDispatcher(
        () => new Proxy({}, { get: () => run }) as KeybindingHandlers,
        platform,
      )
      const event = new KeyboardEvent('keydown', { key, ...held })
      Object.defineProperty(event, 'target', { value: field })
      const toConsole = isConsoleShortcut(event, platform)
      run.mockClear()
      dispatcher.onKeyDown(event)
      if (toConsole) expect(run, `${platform} ${key}`).toHaveBeenCalled()
      return toConsole
    }
    for (const key of ['k', '/', 'o'])
      expect(left('mac', key, { metaKey: true }), key).toBe(true)
    expect(left('other', '/', { ctrlKey: true })).toBe(true)
    // vim's previous file, tmux, the shell: nothing in the console, so theirs.
    for (const key of ['6', '1', ',', 't', 'w'])
      expect(left('mac', key, { ctrlKey: true }), key).toBe(false)
    for (const key of ['k', 't', 'w', 'o', 'c', 'd', '6'])
      expect(left('other', key, { ctrlKey: true }), key).toBe(false)
    expect(left('other', '3', { altKey: true })).toBe(false)
    field.remove()
  })

  it('takes the focus after a menu has given it to its button', async () => {
    const item = document.body.appendChild(document.createElement('button'))
    const trigger = document.body.appendChild(document.createElement('button'))
    const terminal = mount()
    item.focus()
    terminal.focus()
    trigger.focus()
    await surfaces[0].ready()
    expect(surfaces[0].focus).toHaveBeenCalledOnce()
    item.remove()
    trigger.remove()
  })

  it('gives up on an engine that breaks while it is asked where it is', async () => {
    const terminal = mount()
    await surfaces[0].ready()
    const trap = new WebAssembly.RuntimeError('unreachable')
    surfaces[0].isAtBottom.mockImplementation(() => {
      throw trap
    })
    expect(() => act(() => void terminal.isAtBottom())).toThrow(trap)
  })

  it("leaves the page's shortcuts to the page", () => {
    act(() =>
      root.render(
        <SharedTerminal
          pageShortcuts={[{ mac: ['Mod+J', 'Ctrl+`'], other: ['Ctrl+`'] }]}
        />,
      ),
    )
    const { beforeKey } = surfaces[0].options
    const press = (key: string) =>
      beforeKey(new KeyboardEvent('keydown', { key, ctrlKey: true }))
    expect(press('`')).toBe(false)
    expect(press('c')).toBe(true)
  })

  it('throws for the error boundary when xterm does not start either', async () => {
    mount()
    const error = new Error('no canvas')
    fallback.create.mockImplementation(() => {
      throw error
    })
    const failing = async () => {
      await surfaces[0].fail(new Error('no WebAssembly'))
      await settle()
    }
    await expect(failing()).rejects.toBe(error)
    expect(container.childElementCount).toBe(0)
  })

  it('routes scroll and reset to the backend, and holds them until it is there', async () => {
    const terminal = mount()
    // Before a backend: at the bottom by default, reset drops kept output.
    expect(terminal.isAtBottom()).toBe(true)
    terminal.write('kept')
    terminal.reset()
    await surfaces[0].ready()
    expect(surfaces[0].write).not.toHaveBeenCalled()
    terminal.reset()
    terminal.scrollToBottom()
    expect(surfaces[0].resetAndWrite).toHaveBeenLastCalledWith('')
    expect(surfaces[0].scrollToBottom).toHaveBeenCalledOnce()
    surfaces[0].isAtBottom.mockReturnValue(false)
    expect(terminal.isAtBottom()).toBe(false)
  })

  it('repaints on a theme change, even between two dark themes', async () => {
    mount()
    await surfaces[0].ready()
    surfaces[0].setTheme.mockClear()
    // `use-theme` re-stamps data-theme even when light/dark does not change.
    await act(async () => {
      document.documentElement.setAttribute('data-theme', 'ocean')
    })
    expect(surfaces[0].setTheme).toHaveBeenCalled()
    document.documentElement.removeAttribute('data-theme')
  })

  it('tells listeners when the surface scrolls', async () => {
    const terminal = mount()
    const scrolled = vi.fn()
    const stop = terminal.onScroll(scrolled)
    await surfaces[0].ready()
    surfaces[0].options.onScroll?.()
    expect(scrolled).toHaveBeenCalledOnce()
    stop()
    surfaces[0].options.onScroll?.()
    expect(scrolled).toHaveBeenCalledOnce()
  })

  it('gives the marked text, and says when the mark changes', async () => {
    const terminal = mount()
    const changed = vi.fn()
    const stop = terminal.onSelectionChange(changed)
    expect(terminal.getSelection()).toBe('')
    await surfaces[0].ready()
    surfaces[0].getSelection.mockReturnValue('error: no such file')
    surfaces[0].options.onSelectionChange()
    expect(changed).toHaveBeenCalledOnce()
    expect(terminal.getSelection()).toBe('error: no such file')
    stop()
    surfaces[0].options.onSelectionChange()
    expect(changed).toHaveBeenCalledOnce()
  })

  it('searches with the engine', async () => {
    const terminal = mount()
    expect(terminal.canFind()).toBe(false)
    await surfaces[0].ready()
    expect(terminal.canFind()).toBe(true)
    surfaces[0].findMatches.mockReturnValue([{ row: 3, index: 0 }])
    expect(terminal.find('error', 'newest')).toEqual({ index: 0, total: 1 })
    expect(surfaces[0].revealMatch).toHaveBeenCalledWith(
      { row: 3, index: 0 },
      'error',
    )
    terminal.endFind()
    expect(surfaces[0].clearSelection).toHaveBeenCalledOnce()
  })

  it('says where it cannot search', async () => {
    const terminal = mount()
    expect(terminal.find('error', 'newest')).toBeNull()
    await surfaces[0].fail(new Error('no WebAssembly'))
    await settle()
    expect(terminal.find('error', 'newest')).toBeNull()
    expect(terminal.canFind()).toBe(false)
    expect(() => terminal.endFind()).not.toThrow()
  })

  it('does not load the engine until a terminal is shown', () => {
    expect(GhosttyTerminalSurface.create).not.toHaveBeenCalled()
    mount()
    expect(GhosttyTerminalSurface.create).toHaveBeenCalledOnce()
  })

  it('never reaches for the xterm fallback while the engine works', async () => {
    const terminal = mount()
    await surfaces[0].ready()
    terminal.write('hi')
    expect(fallback.create).not.toHaveBeenCalled()
  })

  it('opens only http and https links in the xterm fallback too', async () => {
    const open = vi.spyOn(window, 'open').mockReturnValue(null)
    mount()
    await surfaces[0].fail(new Error('no WebAssembly'))
    await settle()
    const options = fallback.options
    if (!options) throw new Error('no fallback options')
    for (const text of [
      'javascript:alert(1)',
      'data:text/html,https://example.com',
      'file:///etc/passwd',
      'vscode://file/x',
      'mailto:a@example.com',
      'src/main.ts:3',
      'https://',
    ]) {
      expect(options.canOpenLink(text), text).toBe(false)
      options.openLink(text)
    }
    expect(open).not.toHaveBeenCalled()
    for (const text of ['http://example.com/', 'HTTPS://example.com/a?b#c']) {
      expect(options.canOpenLink(text)).toBe(true)
      options.openLink(text)
      expect(open).toHaveBeenCalledWith(
        new URL(text).href,
        '_blank',
        'noopener,noreferrer',
      )
      open.mockClear()
    }
  })

  it('ends a start that StrictMode overtook, and keeps one terminal', async () => {
    const terminal = mount(true)
    terminal.write('hello')
    expect(surfaces).toHaveLength(2)
    await surfaces[0].ready()
    await surfaces[1].ready()
    expect(surfaces[0].dispose).toHaveBeenCalledOnce()
    expect(surfaces[0].write).not.toHaveBeenCalled()
    expect(surfaces[1].write).toHaveBeenCalledWith('hello')
    expect(container.firstElementChild?.childElementCount).toBe(1)
  })

  it('is silent after dispose', async () => {
    const terminal = mount()
    const listener = vi.fn()
    terminal.onData(listener)
    await surfaces[0].ready()
    terminal.dispose()
    terminal.write('x')
    surfaces[0].options.onData('x')
    surfaces[0].options.onResize(1, 1)
    expect(surfaces[0].dispose).toHaveBeenCalledOnce()
    expect(surfaces[0].write).not.toHaveBeenCalled()
    expect(listener).not.toHaveBeenCalled()
    expect(onResize).not.toHaveBeenCalled()
  })
})

describe('what a finger has marked', () => {
  const address = { text: 'https://example.com', low: false }
  const copy = () =>
    container.querySelector<HTMLElement>('[data-terminal] > button')
  const change = () => act(() => surfaces[0].options.onSelectionChange())
  const finger = (mark = address) =>
    act(() => {
      surfaces[0].getSelection.mockReturnValue(mark.text)
      surfaces[0].options.onSelectionChange()
      surfaces[0].options.onTouchMark?.(mark)
    })
  const clipboard = (writeText: () => Promise<void>) =>
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } })

  it('is offered to copy, away from the finger, and then no longer marked', async () => {
    const writeText = vi.fn(async () => {})
    clipboard(writeText)
    mount()
    await surfaces[0].ready()
    // A mouse's mark, or a found match, has its own ways.
    surfaces[0].getSelection.mockReturnValue('other')
    change()
    expect(copy()).toBeNull()
    finger({ ...address, low: true })
    expect(copy()?.classList.contains('top-2')).toBe(true)
    finger()
    expect(copy()?.classList.contains('bottom-16')).toBe(true)
    await act(async () => copy()?.click())
    expect(writeText).toHaveBeenCalledWith(address.text)
    expect(surfaces[0].clearSelection).toHaveBeenCalled()
    change()
    expect(copy()).toBeNull()
  })

  it('is no longer offered once output or a new start has taken it away', async () => {
    const terminal = mount()
    await surfaces[0].ready()
    finger()
    terminal.write('more')
    expect(copy()).not.toBeNull()
    surfaces[0].getSelection.mockReturnValue('')
    act(() => terminal.write('\x1b[2J'))
    expect(copy()).toBeNull()
    finger()
    act(() => terminal.reset())
    expect(copy()).toBeNull()
  })

  it('stays there when it could not be copied, and says so', async () => {
    clipboard(async () => Promise.reject(new Error('refused')))
    document.execCommand = vi.fn(() => false)
    mount()
    await surfaces[0].ready()
    finger()
    await act(async () => copy()?.click())
    expect(copy()?.textContent).toContain("Couldn't copy")
    expect(surfaces[0].clearSelection).not.toHaveBeenCalled()
  })
})

describe("the keys beside a phone's keyboard", () => {
  let sent: string[]
  let field: HTMLTextAreaElement

  /** A terminal on a screen that is touched, or not, with its field in it. */
  async function open(touch: boolean) {
    vi.stubGlobal('matchMedia', (media: string) => ({
      matches: touch && media === '(pointer: coarse)',
      media,
      addEventListener: () => {},
      removeEventListener: () => {},
    }))
    sent = []
    mount().onData((data) => sent.push(new TextDecoder().decode(data)))
    await surfaces[0].ready()
    field = document.createElement('textarea')
    container.querySelector('[data-terminal] > div')?.append(field)
  }
  const bar = () => container.querySelector('[role="toolbar"]')
  const key = (name: string) =>
    container.querySelector<HTMLElement>(`[aria-label="${name}"]`)
  const press = (name: string) => act(() => key(name)?.click())
  const type = (data: string) => act(() => surfaces[0].options.onData(data))

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('are there while the terminal has the focus on a touch screen', async () => {
    await open(true)
    expect(bar()).toBeNull()
    act(() => field.focus())
    expect(bar()).not.toBeNull()
    act(() => field.blur())
    expect(bar()).toBeNull()
  })

  it('stay away where there is a mouse', async () => {
    await open(false)
    act(() => field.focus())
    expect(bar()).toBeNull()
  })

  it('leave the focus where it is, or the keyboard would close', async () => {
    await open(true)
    act(() => field.focus())
    const down = new MouseEvent('mousedown', {
      bubbles: true,
      cancelable: true,
    })
    act(() => key('Tab')?.dispatchEvent(down))
    expect(down.defaultPrevented).toBe(true)
  })

  it('go to the engine, which knows how the program wants them', async () => {
    await open(true)
    act(() => field.focus())
    press('Up')
    press('Control')
    press('Left')
    press('Interrupt')
    press('Slash')
    const keys = surfaces[0].pressKey.mock.calls.map(([event]) => [
      event.key,
      event.ctrlKey,
    ])
    expect(keys).toEqual([
      ['ArrowUp', false],
      ['ArrowLeft', true],
      ['c', true],
      ['/', false],
    ])
  })

  it('come after the word the keyboard still holds back', async () => {
    await open(true)
    act(() => field.focus())
    const { commitComposition, pressKey } = surfaces[0]
    press('Slash')
    expect(commitComposition).toHaveBeenCalledOnce()
    expect(commitComposition.mock.invocationCallOrder[0]).toBeLessThan(
      pressKey.mock.invocationCallOrder[0],
    )
    press('Control')
    expect(commitComposition).toHaveBeenCalledTimes(2)
  })

  it('Ctrl and Alt are for the next character only', async () => {
    await open(true)
    act(() => field.focus())
    press('Control')
    expect(key('Control')?.getAttribute('aria-pressed')).toBe('true')
    type('c')
    expect(key('Control')?.getAttribute('aria-pressed')).toBe('false')
    type('c')
    press('Alt')
    type('b')
    press('Control')
    press('Control')
    type('d')
    expect(sent).toEqual(['\x03', 'c', '\x1bb', 'd'])
  })

  it('Ctrl counts once, for the character that was held back', async () => {
    await open(true)
    act(() => field.focus())
    press('Control')
    surfaces[0].commitComposition.mockImplementation(() =>
      surfaces[0].options.onData('c'),
    )
    press('Slash')
    expect(sent).toEqual(['\x03'])
    expect(surfaces[0].pressKey.mock.calls[0][0]).toMatchObject({
      key: '/',
      ctrlKey: false,
    })
  })

  it('Ctrl goes into the key where the keyboard reports real ones', async () => {
    await open(true)
    act(() => field.focus())
    press('Control')
    const { beforeKey } = surfaces[0].options
    const event = new KeyboardEvent('keydown', {
      key: 'C',
      code: 'KeyC',
      cancelable: true,
    })
    act(() => expect(beforeKey(event)).toBe(false))
    expect(event.defaultPrevented).toBe(true)
    expect(surfaces[0].pressKey.mock.calls[0][0]).toMatchObject({
      key: 'c',
      code: 'KeyC',
      ctrlKey: true,
    })
    act(() => expect(beforeKey(event)).toBe(true))
  })

  it('a word stays a word, also with Ctrl', async () => {
    await open(true)
    act(() => field.focus())
    press('Control')
    type('clear ')
    type('d')
    expect(sent).toEqual(['clear ', 'd'])
  })

  it('Ctrl is off again once the row has gone', async () => {
    await open(true)
    act(() => field.focus())
    press('Control')
    act(() => field.blur())
    act(() => field.focus())
    expect(key('Control')?.getAttribute('aria-pressed')).toBe('false')
  })

  it('keeps free what the keyboard covers', async () => {
    const viewport = Object.assign(new EventTarget(), {
      scale: 1,
      offsetTop: 0,
      height: 400,
    })
    vi.stubGlobal('visualViewport', viewport)
    await open(true)
    const terminal = container.querySelector<HTMLElement>('[data-terminal]')
    if (!terminal) throw new Error('no terminal')
    terminal.getBoundingClientRect = () => ({ top: 50, bottom: 700 }) as DOMRect
    act(() => field.focus())
    expect(terminal.style.paddingBottom).toBe('300px')
    act(() => field.blur())
    expect(terminal.style.paddingBottom).toBe('')
    // Covered nearly whole: no room is made.
    terminal.getBoundingClientRect = () =>
      ({ top: 350, bottom: 700 }) as DOMRect
    act(() => field.focus())
    expect(terminal.style.paddingBottom).toBe('')
  })
})

describe('parseComputedColor', () => {
  it('reads what browsers compute', () => {
    expect(parseComputedColor('rgb(26, 27, 30)')).toEqual({
      r: 26,
      g: 27,
      b: 30,
    })
    expect(parseComputedColor('color(srgb 1 0.5 -1e-7)')).toEqual({
      r: 255,
      g: 128,
      b: 0,
    })
    expect(parseComputedColor('oklch(1 0 0)')).toBeNull()
  })
})
