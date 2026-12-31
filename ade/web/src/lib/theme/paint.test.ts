// @vitest-environment jsdom
import { readFileSync } from 'node:fs'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { applyDocumentTheme, repaintTheme } from '@/hooks/use-theme'
import {
  APPEARANCE_KEY,
  DEFAULT_APPEARANCE,
  startAppearance,
  writeAppearance,
} from '../appearance-prefs'
import { SHARED_STORAGE_KEYS } from '../engine-storage'
import { chooseThemes, subscribeColors } from './colors'
import { PAINT_KEY } from './paint'
import { ROLES } from './palette'

const root = document.documentElement
const html = readFileSync('index.html', 'utf8')
/** The script that runs before the console's own, as it is served. */
const boot = html.slice(html.indexOf('<script>') + 8, html.indexOf('</script>'))

const painted = () =>
  Object.fromEntries(
    ROLES.map((role) => [role, root.style.getPropertyValue(`--${role}`)]),
  )
const nothing = Object.fromEntries(ROLES.map((role) => [role, '']))

/** A page as a reload finds it: nothing on `<html>`, only the storage. */
function open(deviceIsDark = false) {
  root.removeAttribute('style')
  for (const name of root.getAttributeNames()) root.removeAttribute(name)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: deviceIsDark && query.includes('dark'),
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  new Function(boot)()
}

let stop: () => void

beforeEach(() => {
  document.head.innerHTML = '<meta name="theme-color" content="">'
  vi.stubGlobal('matchMedia', undefined)
  applyDocumentTheme('dark')
  const stops = [startAppearance(repaintTheme), subscribeColors(repaintTheme)]
  stop = () => {
    for (const off of stops) off()
  }
})

afterEach(() => {
  writeAppearance(DEFAULT_APPEARANCE)
  chooseThemes({ light: 'iii', dark: 'iii' })
  stop()
  localStorage.clear()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

describe('painting a theme', () => {
  it("leaves nothing on the page for iii's own look", () => {
    chooseThemes({ dark: 'grove' })
    expect(root.dataset.themeId).toBe('grove')
    expect(painted().background).toMatch(/^oklch\(0\.2609 /)

    chooseThemes({ dark: 'iii' })
    expect(painted()).toEqual(nothing)
    expect(root.hasAttribute('data-theme-id')).toBe(false)
    expect(localStorage.getItem(PAINT_KEY)).toBeNull()
  })

  it('has one theme for light and another for dark', () => {
    chooseThemes({ light: 'iris', dark: 'ember' })
    expect(root.dataset.themeId).toBe('ember')
    applyDocumentTheme('light')
    expect(root.dataset.themeId).toBe('iris')
  })

  it("falls back to iii's own look for a theme that is gone, and keeps the choice", () => {
    chooseThemes({ dark: 'deleted-one' })
    expect(painted()).toEqual(nothing)
    expect(localStorage.getItem('iii-appearance')).toContain('deleted-one')
  })

  it('follows the contrast setting', () => {
    chooseThemes({ dark: 'ocean' })
    const standard = painted()['muted-foreground']
    writeAppearance({ contrast: 'more' })
    expect(painted()['muted-foreground']).not.toBe(standard)
  })

  it('tells whoever draws its own colours, from one dark theme to another', async () => {
    chooseThemes({ dark: 'grove' })
    const heard = vi.fn()
    const observer = new MutationObserver(heard)
    observer.observe(root, { attributeFilter: ['data-theme'] })
    chooseThemes({ dark: 'iris' })
    await Promise.resolve()
    expect(heard).toHaveBeenCalled()
    observer.disconnect()
  })
})

describe('painting only what changed', () => {
  it('leaves the editors alone when the chat gets wider', async () => {
    chooseThemes({ dark: 'grove' })
    const heard = vi.fn()
    const observer = new MutationObserver(heard)
    observer.observe(root, { attributeFilter: ['data-theme'] })
    writeAppearance({ chatWidth: 'wide', panelMs: 100 })
    await Promise.resolve()
    expect(heard).not.toHaveBeenCalled()
    observer.disconnect()
  })

  it('forgets the last theme when the new one can not be stored', () => {
    chooseThemes({ dark: 'grove' })
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('full')
    })
    chooseThemes({ dark: 'iris' })
    expect(root.dataset.themeId).toBe('iris')
    expect(localStorage.getItem(PAINT_KEY)).toBeNull()
  })
})

describe('opening the console', () => {
  it('finds the paint and the choice on every engine', () => {
    // index.html reads the plain keys, before the page knows its engine.
    expect(SHARED_STORAGE_KEYS).toContain(PAINT_KEY)
    expect(SHARED_STORAGE_KEYS).toContain(APPEARANCE_KEY)
  })

  it('has every colour before the script arrives, the same ones', () => {
    chooseThemes({ light: 'ember', dark: 'grove' })
    const dark = painted()
    open(true)
    expect(painted()).toEqual(dark)
    expect(root.dataset).toMatchObject({ theme: 'dark', themeId: 'grove' })
    expect(root.style.backgroundColor).not.toBe('')
    expect(document.querySelector('meta')?.content).toBe(dark.sidebar)
  })

  it('is right when the device went from dark to light meanwhile', () => {
    chooseThemes({ light: 'ember', dark: 'grove' })
    open(false)
    expect(root.dataset).toMatchObject({ theme: 'light', themeId: 'ember' })
  })

  it("opens in iii's own look without a theme", () => {
    open(true)
    expect(painted()).toEqual(nothing)
    expect(document.querySelector('meta')?.content).toBe('#171717')
  })

  it('takes nothing but known names and plain colours out of the storage', () => {
    chooseThemes({ dark: 'grove' })
    const good = JSON.parse(localStorage.getItem(PAINT_KEY) ?? '')
    const colors = good.dark.colors
    for (const dark of [
      { id: 'x', colors: { ...colors, card: 'url(https://a.test/x)' } },
      { id: 'x', colors: { ...colors, card: 'red;} body{display:none' } },
      { id: 'x', colors: { background: colors.background } },
      { id: 'X" onload="', colors },
      { id: 'x' },
      'x',
      7,
    ]) {
      localStorage.setItem(PAINT_KEY, JSON.stringify({ dark }))
      open(true)
      expect(painted(), JSON.stringify(dark).slice(0, 60)).toEqual(nothing)
      expect(root.dataset.theme).toBe('dark')
    }
    localStorage.setItem(PAINT_KEY, 'nonsense')
    open(true)
    expect(painted()).toEqual(nothing)
  })

  it('opens when the storage is blocked', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked')
    })
    open(true)
    expect(root.dataset.theme).toBe('dark')
  })
})
