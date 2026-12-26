/// <reference lib="dom" />

import { expect, type Page, test } from '@playwright/test'
import { fixturePage } from './fixture-page'

// The controls every worker page gets from the console, by keyboard, in a real
// browser and without an engine. They say what a page and a person rely on,
// not which library draws it: whatever comes under a control has to pass them.
const ADE = 'http://ade.test'

// One build for the file: the tests share a worker.
test.describe.configure({ mode: 'default' })
test.use({ channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL, video: 'off' })

let answer: Awaited<ReturnType<typeof fixturePage>>

test.beforeAll(async () => {
  test.setTimeout(240_000)
  answer = await fixturePage('shared-controls.fixture.tsx', 'light')
})

async function open(page: Page, control: string) {
  await page.route('**/*', answer)
  await page.goto(`${ADE}/`)
  await page.waitForFunction(() => 'showControl' in window)
  await page.evaluate(
    (name) =>
      (
        window as unknown as { showControl: (name: string) => void }
      ).showControl(name),
    control,
  )
  await page.getByRole('button', { name: 'Before' }).focus()
}

/** What the control told the page since the last look. */
const said = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as { said: string[] }).said.splice(0).join(', '),
  )
const press = async (page: Page, ...keys: string[]) => {
  for (const key of keys) await page.keyboard.press(key)
}
const focused = (page: Page) => page.locator(':focus')

test('a select: opens on the chosen entry, letters find, Escape keeps the choice', async ({
  page,
}) => {
  await open(page, 'select')
  await press(page, 'Tab')
  const select = page.getByRole('combobox', { name: 'Fruit' })
  await expect(select).toBeFocused()

  await press(page, 'Enter')
  await expect(page.getByRole('option', { name: 'Apple' })).toBeFocused()
  // The first entry is the first: nobody lands at the end by accident.
  await press(page, 'ArrowUp')
  await expect(page.getByRole('option', { name: 'Apple' })).toBeFocused()
  await press(page, 'b')
  await expect(page.getByRole('option', { name: 'Banana' })).toBeFocused()
  await press(page, 'Escape')
  await expect(page.getByRole('listbox')).toHaveCount(0)
  await expect(select).toBeFocused()
  expect(await said(page)).toBe('')

  await press(page, 'Enter', 'ArrowDown', 'ArrowDown', 'Enter')
  await expect(select).toBeFocused()
  await expect(select).toHaveText('Blueberry')
  expect(await said(page)).toBe('fruit Blueberry')

  // What can't be chosen isn't, whether the keys reach it or pass it by.
  await press(page, 'Enter')
  await expect(page.getByRole('option', { name: 'Blueberry' })).toBeFocused()
  await press(page, 'Home')
  await expect(page.getByRole('option', { name: 'Apple' })).toBeFocused()
  await press(page, 'End')
  await expect(focused(page)).toHaveText(/Blueberry|Cherry/)
  await press(page, 'Enter', 'Escape')
  expect(await said(page)).not.toContain('Cherry')
})

test('a closed select takes a letter as a choice', async ({ page }) => {
  await open(page, 'select')
  await press(page, 'Tab')
  const select = page.getByRole('combobox', { name: 'Fruit' })
  await expect(select).toBeFocused()
  // A closed select may only get to know its entries a moment after the focus.
  await expect(async () => {
    if ((await select.textContent()) === 'Apple') await press(page, 'b')
    await expect(select).toHaveText('Banana', { timeout: 500 })
  }).toPass({ timeout: 15_000 })
  await expect(page.getByRole('listbox')).toHaveCount(0)
  expect(await said(page)).toBe('fruit Banana')
})

test('a menu: arrows go round, a letter finds, a check keeps it open', async ({
  page,
}) => {
  await open(page, 'menu')
  await press(page, 'Tab', 'Enter')
  await expect(page.getByRole('menuitem', { name: 'Open' })).toBeFocused()

  await press(page, 'ArrowDown')
  await expect(page.getByRole('menuitem', { name: 'Move' })).toBeFocused()
  await press(page, 'Enter')
  await expect(page.getByRole('menu')).toBeVisible()
  expect(await said(page)).toBe('')

  await press(page, 'ArrowDown', 'Enter')
  const pin = page.getByRole('menuitemcheckbox', { name: 'Pin' })
  await expect(pin).toBeFocused()
  await expect(pin).toBeChecked()
  expect(await said(page)).toBe('pinned true')

  await press(page, 'ArrowDown', 'ArrowDown')
  await expect(page.getByRole('menuitem', { name: 'Open' })).toBeFocused()
  await press(page, 'd', 'Enter')
  await expect(page.getByRole('menu')).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Actions' })).toBeFocused()
  expect(await said(page)).toBe('delete')
})

test('a menu gives the focus back: Escape, a click beside it', async ({
  page,
}) => {
  await open(page, 'menu')
  const actions = page.getByRole('button', { name: 'Actions' })
  await press(page, 'Tab', 'ArrowUp')
  await expect(page.getByRole('menuitem', { name: 'Delete' })).toBeFocused()
  await press(page, 'Escape')
  await expect(actions).toBeFocused()

  await press(page, 'Enter')
  await expect(page.getByRole('menu')).toBeVisible()
  // The click only closes the menu: it presses nothing under it.
  const after = await page.getByText('After').boundingBox()
  if (!after) throw new Error('"After" is not on the page')
  await page.mouse.click(after.x + after.width / 2, after.y + after.height / 2)
  await expect(page.getByRole('menu')).toHaveCount(0)
  await expect(actions).toBeFocused()
  expect(await said(page)).toBe('')
})

test('a dialog: keeps the focus in, says its name, gives the focus back', async ({
  page,
}) => {
  await open(page, 'dialog')
  await press(page, 'Tab', 'Enter')
  const dialog = page.getByRole('dialog', { name: 'Rename chat' })
  await expect(dialog).toBeVisible()
  await expect(dialog).toHaveAccessibleDescription('Only the title.')
  await expect(page.getByRole('searchbox', { name: 'Find' })).toBeFocused()

  for (let i = 0; i < 12; i++) {
    await press(page, 'Tab')
    await expect(dialog.locator(':focus')).toHaveCount(1)
  }
  await press(page, 'Escape')
  await expect(dialog).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Rename' })).toBeFocused()
})

test('in a dialog, Escape closes only what is on top', async ({ page }) => {
  await open(page, 'dialog')
  await press(page, 'Tab', 'Enter')
  const dialog = page.getByRole('dialog', { name: 'Rename chat' })
  const find = page.getByRole('searchbox', { name: 'Find' })
  await expect(find).toBeFocused()

  // A search field empties first.
  await page.keyboard.type('abc')
  await press(page, 'Escape')
  await expect(find).toHaveValue('')
  await expect(dialog).toBeVisible()

  const fruit = page.getByRole('combobox', { name: 'Fruit' })
  await fruit.focus()
  await press(page, 'Enter')
  await expect(page.getByRole('option', { name: 'Apple' })).toBeFocused()
  await press(page, 'Escape')
  await expect(page.getByRole('listbox')).toHaveCount(0)
  await expect(dialog).toBeVisible()
  await expect(fruit).toBeFocused()
  // And its list can be used with the pointer, over the dialog.
  await fruit.click()
  await page.getByRole('option', { name: 'Banana' }).click()
  await expect(fruit).toHaveText('Banana')
  // Choosing there is no click outside: the dialog never closed meanwhile.
  expect(await said(page)).toBe('dialog true, fruit Banana')

  await page.getByRole('button', { name: 'Delete', exact: true }).focus()
  await press(page, 'Enter')
  const question = page.getByRole('alertdialog', { name: 'Delete it?' })
  // Enter never confirms by accident.
  await expect(question.getByRole('button', { name: 'Cancel' })).toBeFocused()
  await press(page, 'Escape')
  await expect(question).toHaveCount(0)
  await expect(dialog).toBeVisible()
  expect(await said(page)).toBe('')
})

test('tabs: arrows only move, Enter shows the panel', async ({ page }) => {
  await open(page, 'tabs')
  await press(page, 'Tab')
  await expect(page.getByRole('tab', { name: 'Chat' })).toBeFocused()

  await press(page, 'End')
  await expect(page.getByRole('tab', { name: 'Traces' })).toBeFocused()
  // A tab can load a lot: passing by starts nothing.
  await expect(page.getByRole('tabpanel')).toHaveText('The chat')
  await press(page, 'Enter')
  await expect(page.getByRole('tabpanel', { name: 'Traces' })).toBeVisible()
  await expect(page.getByRole('tabpanel', { name: 'Chat' })).toHaveCount(0)
  expect(await said(page)).toBe('tab traces')

  await press(page, 'ArrowRight')
  await expect(page.getByRole('tab', { name: 'Chat' })).toBeFocused()
  await press(page, 'ArrowRight', 'Enter')
  expect(await said(page)).toBe('')
})

test('a switch and a checkbox: Space, Enter and the form', async ({ page }) => {
  await open(page, 'form')
  await press(page, 'Tab')
  const sound = page.getByRole('switch', { name: 'Sound' })
  await expect(sound).toBeFocused()
  await press(page, 'Space')
  await expect(sound).toBeChecked()
  // A switch is no field: Enter turns it, it doesn't send the form.
  await press(page, 'Enter')
  await expect(sound).not.toBeChecked()
  expect(await said(page)).toBe('sound true, sound false')

  await press(page, 'Tab', 'Space')
  await expect(page.getByRole('checkbox', { name: 'Agree' })).toBeChecked()
  await press(page, 'Enter')
  expect(await said(page)).toBe('agree true, submit agree')
  await page.getByText('Agree').click()
  await expect(page.getByRole('checkbox', { name: 'Agree' })).not.toBeChecked()
})

test('a popover: takes the focus, Escape gives it back, Tab leaves it', async ({
  page,
}) => {
  await open(page, 'popover')
  await press(page, 'Tab', 'Enter')
  await expect(page.getByRole('textbox', { name: 'Name' })).toBeFocused()
  await press(page, 'Escape')
  await expect(page.getByRole('button', { name: 'Filter' })).toBeFocused()
  expect(await said(page)).toBe('popover true, popover false')

  await press(page, 'Enter')
  await expect(page.getByRole('textbox', { name: 'Name' })).toBeFocused()
  await press(page, 'Tab')
  await expect(page.getByRole('textbox', { name: 'Name' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'After' })).toBeFocused()
})

test('segments: arrows only move, Space chooses', async ({ page }) => {
  await open(page, 'segments')
  await press(page, 'Tab', 'ArrowRight')
  await expect(focused(page)).toHaveText('Board')
  expect(await said(page)).toBe('')
  await press(page, 'Space')
  expect(await said(page)).toBe('view board')
})

test('what opens outside the page stays under the page’s own styles', async ({
  page,
}) => {
  for (const [control, popup] of [
    ['select', 'listbox'],
    ['menu', 'menu'],
    ['dialog', 'dialog'],
    ['popover', 'dialog'],
  ] as const) {
    await open(page, control)
    await press(page, 'Tab', 'Enter')
    await expect(
      page.locator('[data-iii-ui="shop"]').getByRole(popup),
    ).toBeVisible()
  }
})
