// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest'
import { installRefreshTurn } from './refresh-turn'

// jsdom has no stylesheet; stand in for the recipe's animation, or the
// glyph reads as reduced motion and the turn ends at once.
function mount(html: string) {
  document.body.innerHTML = html.replaceAll(
    '<svg ',
    '<svg style="animation-name: iii-ui-spin" ',
  )
  return document.body
}

describe('installRefreshTurn', () => {
  let uninstall: () => void = () => {}
  afterEach(() => {
    uninstall()
    document.body.innerHTML = ''
  })

  it('turns a refresh glyph when its button is pressed', () => {
    uninstall = installRefreshTurn()
    mount('<button><svg data-iii-icon="refresh-cw"></svg>Refresh</button>')
    const glyph = document.querySelector('svg') as SVGElement
    document.querySelector('button')?.click()
    expect(glyph.hasAttribute('data-refresh-turn')).toBe(true)
  })

  it('stops on a whole turn once the button is no longer busy', () => {
    uninstall = installRefreshTurn()
    mount('<button><svg data-iii-icon="refresh-cw"></svg></button>')
    const button = document.querySelector('button') as HTMLButtonElement
    const glyph = document.querySelector('svg') as SVGElement
    button.click()
    button.disabled = true
    glyph.dispatchEvent(new Event('animationiteration'))
    expect(glyph.hasAttribute('data-refresh-turn')).toBe(true)
    button.disabled = false
    glyph.dispatchEvent(new Event('animationiteration'))
    expect(glyph.hasAttribute('data-refresh-turn')).toBe(false)
  })

  it('does not turn under reduced motion', () => {
    uninstall = installRefreshTurn()
    document.body.innerHTML =
      '<button><svg data-iii-icon="refresh-cw" style="animation-name: none"></svg></button>'
    document.querySelector('button')?.click()
    expect(document.querySelector('[data-refresh-turn]')).toBeNull()
  })

  it('leaves glyphs that a page already spins, and other icons, alone', () => {
    uninstall = installRefreshTurn()
    mount(
      '<button id="a"><svg class="iii-ui-spin" data-iii-icon="refresh-cw"></svg></button>' +
        '<button id="b"><svg data-iii-icon="plus"></svg></button>',
    )
    document.getElementById('a')?.click()
    document.getElementById('b')?.click()
    expect(document.querySelector('[data-refresh-turn]')).toBeNull()
  })
})
