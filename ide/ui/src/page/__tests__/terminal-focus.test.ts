import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({ components: {} }))

let mayTakeFocus: typeof import('../terminal-view').mayTakeFocus
let terminalOpenedByHand: typeof import('../terminal-view').terminalOpenedByHand

const editor = {
  contains: () => false,
  matches: () => true,
} as unknown as Element
/** The terminal, in a page that has the editor too. */
const terminal = {
  closest: () => ({ contains: (other: Element) => other === editor }),
} as unknown as Element
/** An element around `inside`; a field is one that takes text. */
const element = ({ inside = [] as Element[], field = false } = {}) =>
  ({ contains: (other: Element) => inside.includes(other), matches: () => field }) as unknown as Element
const body = element({ inside: [terminal] })

function page(focused: Element | null, touched: boolean | undefined = true) {
  vi.stubGlobal('document', { activeElement: focused, body })
  vi.stubGlobal('navigator', touched === undefined ? {} : { userActivation: { hasBeenActive: touched } })
}

beforeEach(async () => {
  vi.resetModules()
  vi.useFakeTimers()
  ;({ mayTakeFocus, terminalOpenedByHand } = await import('../terminal-view'))
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('a terminal that comes on screen', () => {
  it('leaves the keyboard alone when it comes back with its chat', () => {
    for (const focused of [null, body, element(), element({ field: true })]) {
      page(focused)
      expect(mayTakeFocus(terminal, focused)).toBe(false)
    }
  })

  it('takes no keyboard in a window that was just reloaded', () => {
    page(element({ inside: [terminal] }), false)
    expect(mayTakeFocus(terminal)).toBe(false)
  })

  it('takes it from the page around it, which the console focuses to open it', () => {
    page(element({ inside: [terminal] }))
    expect(mayTakeFocus(terminal)).toBe(true)
  })

  it('takes it when somebody opened it, from a button, a menu or the editor', () => {
    terminalOpenedByHand()
    for (const [focused, asked] of [
      [body, null],
      [element(), element()],
      [editor, editor],
    ]) {
      page(focused)
      expect(mayTakeFocus(terminal, asked)).toBe(true)
    }
  })

  it('does not take it from the message box, gone to meanwhile or in use all along', () => {
    terminalOpenedByHand()
    const box = element({ field: true })
    page(box)
    expect(mayTakeFocus(terminal, element())).toBe(false)
    // Opened a moment ago, and then another chat, whose terminal comes back.
    expect(mayTakeFocus(terminal, box)).toBe(false)
  })

  it('forgets the opening after a while', () => {
    terminalOpenedByHand()
    vi.advanceTimersByTime(11_000)
    page(body)
    expect(mayTakeFocus(terminal)).toBe(false)
  })

  it('that another window brought to the front leaves the message box alone', async () => {
    const { writingOutside } = await import('../terminal-view')
    const box = element({ field: true })
    page(box)
    expect(writingOutside(element())).toBe(true)
    // The editor of the same page, or the tab somebody clicked.
    expect(writingOutside(element({ inside: [box] }))).toBe(false)
    page(element())
    expect(writingOutside(element())).toBe(false)
  })
})
