// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  applyDocumentTheme,
  applyThemePreference,
  repaintTheme,
} from '@/hooks/use-theme'
import {
  DEFAULT_APPEARANCE,
  readAppearance,
  startAppearance,
  writeAppearance,
} from '@/lib/appearance-prefs'
import { addedThemes, deleteHere } from '@/lib/theme/library'
import { PAINT_KEY } from '@/lib/theme/paint'
import { ThemeRows } from './ThemeRows'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement
let stop: () => void
const page = document.documentElement
const background = () => page.style.getPropertyValue('--background')

beforeEach(() => {
  applyThemePreference('dark')
  applyDocumentTheme('dark')
  stop = startAppearance(repaintTheme)
  host = document.createElement('ul')
  document.body.append(host)
  root = createRoot(host)
  act(() =>
    root.render(
      <TooltipProvider>
        <ThemeRows />
      </TooltipProvider>,
    ),
  )
})

afterEach(() => {
  act(() => {
    root.unmount()
    writeAppearance(DEFAULT_APPEARANCE)
    for (const { id } of addedThemes()) deleteHere(id)
  })
  stop()
  host.remove()
  localStorage.clear()
})

const press = (label: string) =>
  act(async () => {
    const button = [...host.querySelectorAll('button')].find(
      (one) =>
        one.textContent === label || one.getAttribute('aria-label') === label,
    )
    if (!button) throw new Error(`no button ${label}`)
    button.click()
  })
function type(label: string, value: string) {
  const input =
    host.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`) ??
    host.querySelector<HTMLInputElement>('section input:not([type="color"])')
  act(() => {
    // React listens to the value through the element's own setter.
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(input, value)
    input?.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

it('shows a new theme on the page at once, and chooses it when saved', async () => {
  await press('Make a theme')
  type('Page', '#102030')
  const shown = background()
  expect(shown).toMatch(/^oklch/)
  // Nothing is kept before it is saved, not for the next opening either.
  expect(addedThemes()).toEqual([])
  expect(localStorage.getItem(PAINT_KEY)).toBeNull()

  type('Name', 'Deep Sea')
  await press('Save theme')
  expect(addedThemes().map(({ name }) => name)).toEqual(['Deep Sea'])
  expect(readAppearance()).toMatchObject({
    darkTheme: 'deep-sea',
    lightTheme: 'iii',
  })
  expect(background()).toBe(shown)
  expect(localStorage.getItem(PAINT_KEY)).toContain('deep-sea')
})

it('puts everything back when it is left', async () => {
  act(() => void writeAppearance({ darkTheme: 'grove' }))
  const before = background()
  await press('Make a theme')
  type('Page', '#400000')
  expect(background()).not.toBe(before)
  await press('Cancel')
  expect(background()).toBe(before)
  expect(addedThemes()).toEqual([])

  await press('Make a theme')
  await press('Light')
  expect(page.dataset.theme).toBe('light')
  act(() => root.render(null))
  expect(page.dataset.theme).toBe('dark')
  expect(background()).toBe(before)
})

it('goes a step back', async () => {
  await press('Make a theme')
  const start = background()
  type('Page', '#103010')
  await press('Undo')
  expect(background()).toBe(start)
})

it('takes no name another theme has', async () => {
  await press('Make a theme')
  await press('Save theme')
  await press('Make a theme')
  type('Name', 'My theme')
  await press('Save theme')
  expect(host.querySelector('[role="alert"]')?.textContent).toContain(
    'There is a theme called “My theme” already.',
  )
  expect(addedThemes()).toHaveLength(1)
})

it('stays chosen under a new name', async () => {
  await press('Make a theme')
  await press('Save theme')
  await press('Edit My theme')
  type('Name', 'Better')
  await press('Save theme')
  // Another device that has chosen it still has it.
  expect(addedThemes()).toMatchObject([{ id: 'my-theme', name: 'Better' }])
  expect(readAppearance().darkTheme).toBe('my-theme')
})

it('shows a theme the mouse points at, and only as long as it does', async () => {
  const group = host.querySelector('[aria-label="Dark theme"]')
  const card = [...(group?.querySelectorAll('button') ?? [])].find(
    (one) => one.textContent === 'Iris',
  )
  const point = (target: Element | null | undefined, name: string) =>
    act(() => {
      const event = new MouseEvent(name, { bubbles: true })
      Object.defineProperty(event, 'pointerType', { value: 'mouse' })
      target?.dispatchEvent(event)
    })
  point(card, 'pointerover')
  expect(page.dataset.themeId).toBe('iris')
  expect(readAppearance().darkTheme).toBe('iii')
  point(group, 'pointerout')
  expect(page.hasAttribute('data-theme-id')).toBe(false)
})

/** What waits for the next picture has happened when the one after comes. */
const nextFrame = () =>
  act(async () => {
    await new Promise((resolve) =>
      requestAnimationFrame(() => requestAnimationFrame(resolve)),
    )
  })

it('follows the switch between light and dark in the header', async () => {
  await press('Make a theme')
  const pressed = () =>
    host.querySelector('section [aria-pressed="true"]')?.textContent
  expect(pressed()).toBe('Dark')
  act(() => applyThemePreference('light'))
  await nextFrame()
  expect(pressed()).toBe('Light')
  expect(page.dataset.theme).toBe('light')
})

it('changes every kind of text with one colour', async () => {
  await press('Make a theme')
  await press('All colours')
  type('Text', '#ffcc00')
  const text = (role: string) => page.style.getPropertyValue(`--${role}`)
  for (const role of ['card', 'popover', 'secondary', 'accent']) {
    expect(text(`${role}-foreground`), role).toBe(text('foreground'))
  }
})

it('shows a line as it looks on the page, not as solid white', async () => {
  await press('Make a theme')
  await press('All colours')
  const lines = host.querySelector<HTMLInputElement>('[aria-label="Lines"]')
  expect(lines?.value).toMatch(/^#([0-3][0-9a-f])\1\1$/)
})

it('takes the focus with it', async () => {
  await press('Make a theme')
  expect(document.activeElement).toBe(
    host.querySelector('section input:not([type="color"])'),
  )
  await press('Save theme')
  await nextFrame()
  expect(document.activeElement?.textContent).toBe('Make a theme')
  expect(host.querySelector('[aria-live]')?.textContent).toBe(
    '“My theme” is saved.',
  )
})

it('shows what was clicked, wherever the mouse stays', async () => {
  const group = host.querySelector('[aria-label="Dark theme"]')
  const card = (name: string) =>
    [...(group?.querySelectorAll('button') ?? [])].find(
      (one) => one.textContent === name,
    )
  act(() => {
    const over = new MouseEvent('pointerover', { bubbles: true })
    Object.defineProperty(over, 'pointerType', { value: 'mouse' })
    card('Grove')?.dispatchEvent(over)
    card('Grove')?.click()
    card('Grove')?.focus()
  })
  expect(localStorage.getItem(PAINT_KEY)).toContain('grove')
  act(() => {
    card('Grove')?.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }),
    )
  })
  expect(page.dataset.themeId).toBe('ocean')
})

it('puts everything back when the browser has no room', async () => {
  await press('Make a theme')
  const full = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('full')
  })
  await press('Save theme')
  expect(host.querySelector('[role="alert"]')?.textContent).toBe(
    'The theme wasn’t saved. The browser has no room for it.',
  )
  await press('Cancel')
  full.mockRestore()
  expect(addedThemes()).toEqual([])
  expect(background()).toBe('')
})

it('keeps the focus in the editor when a button goes away', async () => {
  await press('Make a theme')
  await press('Light')
  await nextFrame()
  await press('Add light colours')
  await nextFrame()
  expect(document.activeElement?.getAttribute('aria-label')).toBe('Page')
  await press('Work out buttons again')
  await nextFrame()
  expect(document.activeElement?.getAttribute('aria-label')).toBe('Buttons')
})

it('saves nothing when the choice can not be kept', async () => {
  act(() => void writeAppearance({ darkTheme: 'grove' }))
  await press('Make a theme')
  const set = Storage.prototype.setItem
  const full = vi
    .spyOn(Storage.prototype, 'setItem')
    .mockImplementation(function (this: Storage, key, value) {
      if (key === 'iii-appearance') throw new Error('full')
      set.call(this, key, value)
    })
  await press('Save theme')
  full.mockRestore()
  expect(host.querySelector('[role="alert"]')?.textContent).toContain('no room')
  expect(addedThemes()).toEqual([])
  expect(readAppearance().darkTheme).toBe('grove')
})

it("marks a theme that isn't one of iii's", async () => {
  await press('Make a theme')
  await press('Save theme')
  const cards = host.querySelectorAll('[aria-label="Dark theme"] button')
  expect(
    [...cards].filter((one) => one.textContent?.includes('yours')),
  ).toHaveLength(1)
})
