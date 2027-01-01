// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { openMentionTarget } from '@/components/chat/mentions/open-mention'
import { useWebLink } from '@/hooks/use-web-link'
import { Markdown } from './markdown'
import {
  canOpenInIii,
  isEngineLocalhost,
  linkOpensIn,
  saveLinkChoice,
} from './open-link'
import { resetPanelContextForTests, subscribePanelOpen } from './panel-context'
import { registerExtPage } from './ui-slots'

const PEARS = 'https://pears.example/'
const DEV = 'http://localhost:5173/'

let container: HTMLDivElement
let root: Root
const asked = vi.fn()
const popup = vi.fn()
let removePage: () => void

const register = () =>
  registerExtPage({
    id: 'browser',
    belongsTo: 'chat',
    title: 'browser',
    scope: 'browser',
    path: 'browser/page.js',
    render: () => null,
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('open', popup)
  localStorage.clear()
  window.location.hash = ''
  resetPanelContextForTests()
  asked.mockReset()
  popup.mockReset()
  removePage = register()
  subscribePanelOpen((event) => asked(event.pageId, event.context))
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(() => {
  act(() => root.unmount())
  container.remove()
  removePage()
  resetPanelContextForTests()
  vi.unstubAllGlobals()
})

const inIii = (url: string) => [
  'browser',
  { type: 'new-tab', url, reuse: true },
]

describe('an older browser worker', () => {
  it('gets no links: its page would open a blank tab', () => {
    removePage()
    removePage = registerExtPage({
      id: 'browser',
      title: 'browser',
      scope: 'browser',
      path: 'browser/page.js',
      render: () => null,
    })
    saveLinkChoice('iii')
    expect(canOpenInIii(DEV)).toBe(false)
    expect(linkOpensIn(DEV)).toBe('own')
    expect(linkOpensIn(PEARS)).toBe('own')
  })
})

/** The event's own effect is the person's browser: true when it was left. */
function send(type: string, init: MouseEventInit = {}, selector = 'a') {
  const target = container.querySelector(selector)
  if (!target) throw new Error(`no ${selector}`)
  let left = false
  act(() => {
    left = target.dispatchEvent(
      new MouseEvent(type, { bubbles: true, cancelable: true, ...init }),
    )
  })
  return left
}

const show = (text: string) =>
  act(() => root.render(<Markdown>{text}</Markdown>))
const menuRows = () => [
  ...document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
]

describe('which addresses are the engine’s own', () => {
  it('knows every way to write localhost, and nothing that looks like it', () => {
    for (const url of [
      'http://localhost:5173',
      'https://localhost/',
      'http://LOCALHOST:80/a',
      'http://app.localhost:3000/',
      'http://127.0.0.1:8080/x?y#z',
      'http://127.8.9.1/',
      'http://[::1]:4321/',
      'http://0.0.0.0:8000/',
      'http://localhost.:5173/',
      'http://app.localhost.:5173/',
      'http://[::]:4321/',
      'http://[::ffff:127.0.0.1]:4321/',
    ])
      expect(isEngineLocalhost(url), url).toBe(true)
    for (const url of [
      PEARS,
      'https://localhost.example/',
      'https://notlocalhost/',
      'https://127.0.0.1.example/',
      'http://192.168.1.4:3000/',
      'http://[::ffff:192.168.1.4]:3000/',
      'http://[fe80::1]:3000/',
      'http://localhost:5173@pears.example/',
      'ftp://localhost/',
      'localhost:5173',
      '',
    ])
      expect(isEngineLocalhost(url), url).toBe(false)
  })
})

describe('a click on a link in a chat', () => {
  it('is left to the person’s browser, unless they chose iii’s', () => {
    show(`[pears](${PEARS})`)
    expect(send('click')).toBe(true)
    expect(asked).not.toHaveBeenCalled()

    saveLinkChoice('iii')
    expect(send('click')).toBe(false)
    expect(asked.mock.calls).toEqual([inIii(PEARS)])
    expect(popup).not.toHaveBeenCalled()
  })

  it('goes to iii’s browser for localhost from the start', () => {
    show(`It runs on ${DEV} now.`)
    expect(send('click')).toBe(false)
    expect(asked.mock.calls).toEqual([inIii(DEV)])
  })

  it('goes to the person’s own browser for localhost too, if they chose that', () => {
    saveLinkChoice('own-all')
    show(`[dev](${DEV})`)
    expect(send('click')).toBe(true)
    expect(asked).not.toHaveBeenCalled()
    // The menu still offers both.
    expect(send('contextmenu', { clientX: 5, clientY: 5 })).toBe(false)
    expect(menuRows()).toHaveLength(3)
  })

  it('takes a choice it does not know for none', () => {
    localStorage.setItem('iii-link-browser', 'another')
    expect(linkOpensIn(DEV)).toBe('iii')
    expect(linkOpensIn(PEARS)).toBe('own')
  })

  it('does the same for an address in inline code', () => {
    show(`Open \`${DEV}\`.`)
    send('click')
    expect(asked.mock.calls).toEqual([inIii(DEV)])
  })

  it('goes to the person’s browser with a modifier or another button', () => {
    saveLinkChoice('iii')
    show(`[dev](${DEV})`)
    for (const key of ['metaKey', 'ctrlKey', 'shiftKey'])
      expect(send('click', { [key]: true }), key).toBe(true)
    expect(send('auxclick', { button: 1 })).toBe(true)
    expect(popup).not.toHaveBeenCalled()
    // By itself Chrome would download the page.
    expect(send('click', { altKey: true })).toBe(false)
    expect(popup).toHaveBeenCalledWith(DEV, '_blank', 'noopener,noreferrer')
    expect(asked).not.toHaveBeenCalled()
  })

  it('stays a plain link when iii’s browser is missing', () => {
    saveLinkChoice('iii')
    removePage()
    show(`[dev](${DEV})`)
    expect(send('click')).toBe(true)
    expect(send('contextmenu', { clientX: 5, clientY: 5 })).toBe(true)
    expect(asked).not.toHaveBeenCalled()
  })

  it('stays one on a page without a workspace', () => {
    for (const hash of ['#/worker/ide', '#/traces']) {
      window.location.hash = hash
      expect(canOpenInIii(DEV), hash).toBe(false)
      expect(linkOpensIn(DEV), hash).toBe('own')
    }
  })

  it('leaves addresses that are not on the web alone', () => {
    saveLinkChoice('iii')
    show('[mail](mailto:pears@pears.example)')
    expect(send('click')).toBe(true)
    expect(send('click', { altKey: true })).toBe(true)
    expect(send('contextmenu', { clientX: 5, clientY: 5 })).toBe(true)
    expect(popup).not.toHaveBeenCalled()
  })
})

describe('the right mouse button', () => {
  const open = () => send('contextmenu', { clientX: 40, clientY: 60 })
  const pick = async (label: string) => {
    const row = menuRows().find((item) => item.textContent?.includes(label))
    await act(async () => row?.click())
  }

  it('offers both browsers and the address', async () => {
    show(`[pears](${PEARS})`)
    expect(open()).toBe(false)
    expect(menuRows().map((row) => row.textContent)).toEqual([
      "Open in iii's browser",
      'Open in your browser',
      'Copy link',
    ])
    await pick("iii's browser")
    expect(asked.mock.calls).toEqual([inIii(PEARS)])
  })

  it('opens the person’s browser for localhost too', async () => {
    show(`[dev](${DEV})`)
    open()
    await pick('your browser')
    expect(popup).toHaveBeenCalledWith(DEV, '_blank', 'noopener,noreferrer')
    expect(asked).not.toHaveBeenCalled()
  })

  it('leaves the browser’s own menu with Shift', () => {
    show(`[pears](${PEARS})`)
    expect(send('contextmenu', { shiftKey: true, clientX: 5 })).toBe(true)
    expect(menuRows()).toEqual([])
  })
})

describe('what stands for a link without being one', () => {
  function Row({ url }: { url: string }) {
    const { handlers, menu } = useWebLink(url)
    return (
      <>
        <button type="button" {...handlers}>
          row
        </button>
        {menu}
      </>
    )
  }

  it('a row follows the same rules, and opens the window itself', () => {
    act(() => root.render(<Row url={PEARS} />))
    send('click', {}, 'button')
    send('click', { metaKey: true }, 'button')
    send('auxclick', { button: 1 }, 'button')
    expect(popup).toHaveBeenCalledTimes(3)
    send('auxclick', { button: 2 }, 'button')
    expect(popup).toHaveBeenCalledTimes(3)
    expect(asked).not.toHaveBeenCalled()

    act(() => root.render(<Row url={DEV} />))
    send('click', {}, 'button')
    expect(asked.mock.calls).toEqual([inIii(DEV)])
    send('contextmenu', { clientX: 1, clientY: 1 }, 'button')
    expect(menuRows()).toHaveLength(3)
  })

  it('a mention does, and still refuses what is no web address', () => {
    expect(openMentionTarget({ url: DEV })).toBe(true)
    expect(asked.mock.calls).toEqual([inIii(DEV)])
    openMentionTarget({ url: PEARS })
    expect(popup).toHaveBeenCalledTimes(1)
    expect(openMentionTarget({ url: 'javascript:alert(1)' })).toBe(false)
    expect(popup).toHaveBeenCalledTimes(1)
  })
})
