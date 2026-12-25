// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { addedThemes, deleteTheme } from '@/lib/theme/library'
import { AddedThemesRow } from './AddedThemesRow'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement

beforeEach(() => {
  host = document.createElement('ul')
  document.body.append(host)
  root = createRoot(host)
  act(() =>
    root.render(
      <TooltipProvider>
        <AddedThemesRow draft={null} onDraft={() => {}} />
      </TooltipProvider>,
    ),
  )
})

afterEach(() => {
  act(() => {
    root.unmount()
    for (const { id } of addedThemes()) deleteTheme(id)
  })
  host.remove()
  localStorage.clear()
})

const nord = (background: string) =>
  JSON.stringify({ name: 'Nord', colors: { 'editor.background': background } })

async function choose(files: Record<string, string>) {
  const input = host.querySelector<HTMLInputElement>('input[type="file"]')
  Object.defineProperty(input, 'files', {
    configurable: true,
    value: Object.entries(files).map(([name, text]) => ({
      name,
      size: text.length,
      text: async () => text,
    })),
  })
  await act(async () => {
    input?.dispatchEvent(new Event('change', { bubbles: true }))
    await new Promise((resolve) => setTimeout(resolve, 20))
  })
}
const press = (label: string) =>
  act(() =>
    [...host.querySelectorAll('button')]
      .find((button) => button.getAttribute('aria-label') === label)
      ?.click(),
  )
const said = () => host.querySelector('[aria-live="polite"]')?.textContent ?? ''

it('adds a theme, and says for each file what became of it', async () => {
  await choose({ 'nord.json': nord('#2e3440'), 'broken.json': '{' })
  expect(addedThemes().map(({ name }) => name)).toEqual(['Nord'])
  expect(said()).toContain('“Nord” is added.')
  expect(said()).toContain(
    'broken.json: This file is broken or isn’t JSON. Nothing was changed.',
  )
  expect(host.textContent).toContain('Dark only')
})

it('asks before it replaces one, and changes nothing until then', async () => {
  await choose({ 'nord.json': nord('#2e3440') })
  const before = addedThemes()
  await choose({ 'nord.json': nord('#101010') })
  expect(said()).toContain('You already have a theme called “Nord”.')
  expect(addedThemes()).toEqual(before)

  press('Keep both Nord')
  expect(addedThemes().map(({ name }) => name)).toEqual(['Nord', 'Nord 2'])
  await choose({ 'nord.json': nord('#101010') })
  press('Replace Nord')
  expect(addedThemes()).toHaveLength(2)
  expect(addedThemes()[0].dark).toEqual(addedThemes()[1].dark)
})

it('takes no whole folder', async () => {
  const many = Object.fromEntries(
    Array.from({ length: 21 }, (_, n) => [`${n}.json`, nord('#2e3440')]),
  )
  await choose(many)
  expect(said()).toContain('Choose at most 20 files at once.')
  expect(addedThemes()).toEqual([])
})

it('keeps a question open while something else happens', async () => {
  await choose({ 'nord.json': nord('#2e3440') })
  await choose({ 'nord.json': nord('#101010') })
  await choose({ 'broken.json': '{' })
  expect(said()).toContain('You already have a theme called “Nord”.')
  expect(said()).toContain('broken.json')
})

it('names the theme that is there, and no other', async () => {
  const named = (name: string) => nord('#2e3440').replace('Nord', name)
  await choose({ 'a.json': named('Dark'), 'b.json': named('Dark+') })
  expect(addedThemes().map(({ name }) => name)).toEqual(['Dark', 'Dark+'])
  await choose({ 'c.json': named('DARK') })
  expect(said()).toContain('You already have a theme called “Dark”.')
})

it("lets nobody's theme go by the name of one of iii's", async () => {
  const named = (name: string) => nord('#2e3440').replace('Nord', name)
  await choose({ 'a.json': named('Grove'), 'b.json': named('iii') })
  expect(addedThemes().map(({ name }) => name)).toEqual(['Grove 2', 'iii 2'])
})

it('takes no signs from a file name that turn the sentence', async () => {
  await choose({ 'ev\u202Eil.json': '{' })
  expect(said()).not.toContain('\u202E')
  expect(said()).toContain('ev il.json: This file is broken')
})
