// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { optionKeyLabel, optionKeysAt, optionPicked } from './question-keys'

const MAC = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)'
const LINUX = 'Mozilla/5.0 (X11; Linux x86_64)'

const pane = (id: string, inside: string) =>
  `<div data-workspace-pane-id="${id}">${inside}</div>`
const chat = (id: string, panel = true) => `
  <section data-chat-session-id="${id}">
    <button id="${id}-row"></button>
    <footer>
      ${panel ? '<div data-question-panel><button class="option"></button></div>' : ''}
      <div id="${id}-field" contenteditable="true"></div>
    </footer>
  </section>`

const get = (selector: string) => {
  const found = document.querySelector<HTMLElement>(selector)
  if (!found) throw new Error(`no ${selector}`)
  return found
}
const press = (
  target: string,
  init: KeyboardEventInit,
  chatId = 'one',
): number | null => {
  let picked: number | null = null
  const listen = (event: KeyboardEvent) => {
    picked = optionPicked(event, get(`[data-chat-session-id="${chatId}"]`))
  }
  document.addEventListener('keydown', listen)
  get(target).dispatchEvent(
    new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init }),
  )
  document.removeEventListener('keydown', listen)
  return picked
}
const TWO = { key: '2', code: 'Digit2' }

beforeEach(() => {
  vi.stubGlobal('navigator', { userAgent: MAC })
  document.body.innerHTML = pane('p1', chat('one'))
})
afterEach(() => {
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

describe('a bare digit', () => {
  // Prevents: "3 beds of 2 kg" loses its 3, or answers with the third option.
  it('picks in the question and is text everywhere else', () => {
    expect(press('.option', TWO)).toBe(2)
    expect(press('body', TWO)).toBeNull()
    expect(press('#one-row', TWO)).toBeNull()
    expect(press('#one-field', TWO)).toBeNull()
  })

  it.each([
    ['Command', { metaKey: true }],
    ['Control', { ctrlKey: true }],
    ['Option', { altKey: true }],
  ])('with %s is somebody else’s', (_name, modifier) => {
    expect(press('.option', { ...TWO, ...modifier })).toBeNull()
  })

  it.each(['dialog', 'menu', 'listbox', 'combobox'])(
    'inside a %s stays there',
    (role) => {
      get('[data-question-panel]').insertAdjacentHTML(
        'beforeend',
        `<div role="${role}"><button id="in"></button></div>`,
      )
      expect(press('#in', TWO)).toBeNull()
    },
  )

  it('inside a field of an open shadow root types', () => {
    get('[data-question-panel]').innerHTML = '<div id="host"></div>'
    const shadow = get('#host').attachShadow({ mode: 'open' })
    shadow.innerHTML = '<input>'
    shadow.querySelector('input')?.focus()
    expect(press('#host', TWO)).toBeNull()
  })

  it('that is no option key does nothing', () => {
    expect(press('.option', { key: '0', code: 'Digit0' })).toBeNull()
    expect(press('.option', { key: 'F1', code: 'F1' })).toBeNull()
  })
})

describe('with several panes', () => {
  it('a digit belongs to the question it was pressed in', () => {
    document.body.innerHTML = pane('p1', chat('one')) + pane('p2', chat('two'))
    const inTwo = '[data-chat-session-id="two"] .option'
    expect(press(inTwo, TWO, 'two')).toBe(2)
    expect(press(inTwo, TWO, 'one')).toBeNull()
  })

  it('a tab behind the shown one hears nothing', () => {
    document.body.innerHTML = `<div inert>${pane('p1', chat('one'))}</div>`
    expect(press('.option', TWO)).toBeNull()
  })
})

describe('the modifier and a digit in the answer field', () => {
  it('picks with Option on a Mac, whatever the key would type', () => {
    const option = { altKey: true, code: 'Digit2' }
    expect(press('#one-field', { ...option, key: '™' })).toBe(2)
    // A layout where Option+digit types a character people need.
    expect(press('#one-field', { ...option, key: '#' })).toBeNull()
  })

  it('leaves Alt+digit to the workspaces elsewhere', () => {
    vi.stubGlobal('navigator', { userAgent: LINUX })
    const alt = { altKey: true, code: 'Digit1', key: '1' }
    expect(press('#one-field', alt)).toBeNull()
    expect(press('.option', alt)).toBeNull()
    expect(press('.option', { code: 'Digit1', key: '1' })).toBe(1)
  })

  it.each([
    ['the number pad', { altKey: true, code: 'Numpad2', key: '2' }],
    ['Shift', { altKey: true, shiftKey: true, code: 'Digit2', key: '€' }],
    ['Control', { ctrlKey: true, code: 'Digit2', key: '2' }],
    ['Command', { altKey: true, metaKey: true, code: 'Digit2', key: '™' }],
  ])('not with %s', (_name, init) => {
    expect(press('#one-field', init)).toBeNull()
  })

  it('says so on the key caps', () => {
    const cap = (focused: string) =>
      optionKeyLabel(
        3,
        optionKeysAt(get(focused), get('[data-chat-session-id="one"]')),
      )
    expect(cap('.option')).toBe('3')
    expect(cap('#one-field')).toBe('⌥3')
    expect(cap('body')).toBeNull()
    expect(cap('#one-row')).toBeNull()
    vi.stubGlobal('navigator', { userAgent: LINUX })
    expect(cap('.option')).toBe('3')
    expect(cap('#one-field')).toBeNull()
  })
})
