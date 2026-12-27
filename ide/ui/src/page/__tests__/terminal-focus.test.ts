import { afterEach, describe, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => ({ components: {} }))
import { mayTakeFocus } from '../terminal-view'

const terminal = {} as Element
const element = (...inside: Element[]) =>
  ({ contains: (other: Element) => inside.includes(other) }) as unknown as Element

function page(focused: Element | null, touched: boolean | undefined) {
  vi.stubGlobal('document', { activeElement: focused })
  vi.stubGlobal('navigator', touched === undefined ? {} : { userActivation: { hasBeenActive: touched } })
}
afterEach(() => vi.unstubAllGlobals())

describe('a terminal that comes on screen', () => {
  it('takes no keyboard in a page that was just reloaded', () => {
    page(element(terminal), false)
    expect(mayTakeFocus(terminal)).toBe(false)
  })

  it('takes it when nothing has it, or the page around the terminal', () => {
    page(null, true)
    expect(mayTakeFocus(terminal)).toBe(true)
    page(element(terminal), true)
    expect(mayTakeFocus(terminal)).toBe(true)
  })

  it('takes it from the button that asked, and from nothing else', () => {
    const button = element()
    page(button, true)
    expect(mayTakeFocus(terminal, button)).toBe(true)
    const composer = element()
    page(composer, true)
    expect(mayTakeFocus(terminal, button)).toBe(false)
  })

  it('works in a browser that cannot say whether the page was touched', () => {
    page(element(terminal), undefined)
    expect(mayTakeFocus(terminal)).toBe(true)
  })
})
