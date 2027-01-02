import { expect, type Page } from '@playwright/test'

/** ⌘K → Model providers: iii's providers and their settings, at any width. */
export async function openProviders(page: Page) {
  await page.keyboard.press('ControlOrMeta+k')
  const palette = page.getByRole('dialog')
  await palette.getByRole('textbox').fill('>model providers')
  await palette.getByRole('button', { name: /^Model providers/ }).click()
  await expect(page.getByRole('dialog', { name: 'Providers' })).toBeVisible()
}
