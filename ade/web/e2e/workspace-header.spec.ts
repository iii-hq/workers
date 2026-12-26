import { expect, type Page, test } from '@playwright/test'

async function open(page: Page, query: string) {
  // Playwright's own reads count as the person's first press.
  await page.addInitScript(() =>
    Object.defineProperty(navigator, 'userActivation', {
      value: { hasBeenActive: false },
    }),
  )
  await page.goto(`/e2e/workers-harness/index.html?${query}`)
}
const shown = (page: Page) => page.locator('main')

/** Nothing wider than the screen, and every target a finger's size on a phone. */
async function fits(page: Page, phone: boolean) {
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth - innerWidth,
    ),
  ).toBeLessThanOrEqual(0)
  if (!phone) return
  const small = await page
    .locator('header:visible button, [data-phone-tabs] button')
    .evaluateAll((buttons) =>
      buttons
        .filter((b) => b.getBoundingClientRect().height < 44)
        .map((b) => b.getAttribute('aria-label') ?? b.textContent),
    )
  expect(small).toEqual([])
}

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark']) {
    const phone = width < 640
    const at = `${width} ${theme}`
    const tab = (page: Page, name: RegExp) =>
      phone
        ? page.locator('[data-phone-tabs]').getByRole('button', { name })
        : page.getByRole('tab', { name })

    test.describe(at, () => {
      test.use({ viewport: { width, height: phone ? 844 : 900 } })

      test('opens on the page that opens first, with its number on the tab whatever is in front', async ({
        page,
      }) => {
        await open(page, `header=worker&theme=${theme}`)
        await expect(shown(page)).toHaveText('Page A')
        const activity = tab(page, /^Activity 3 need you/)
        await expect(activity).toBeVisible()
        await tab(page, /^chat/i).click()
        await expect(shown(page)).toHaveText('chat')
        await expect(activity).toBeVisible()
        await fits(page, phone)
      })

      test('says nothing in the number’s place when nothing needs the person', async ({
        page,
      }) => {
        await open(page, `header=worker&needs=0&theme=${theme}`)
        await expect(tab(page, /^Activity( Close Activity)?$/)).toBeVisible()
        await expect(page.locator('[data-needs]')).toHaveCount(0)
      })

      test('leaves a person with tabs where they were', async ({ page }) => {
        await open(page, `header=worker&tabs=mine&theme=${theme}`)
        await expect(tab(page, /^Activity 3 need you/)).toBeVisible()
        await expect(shown(page)).toHaveText('traces')
        await fits(page, phone)
      })

      if (phone)
        test('a long name starts at its start and gives way to its number', async ({
          page,
        }) => {
          await open(page, `header=worker&tabs=wide&theme=${theme}`)
          const wide = tab(page, /^Activity \+ chat/)
          await expect(wide.locator('[data-needs]')).toBeInViewport({
            ratio: 1,
          })
          const starts = await wide.evaluate((button) => {
            const name = document.createRange()
            name.selectNodeContents(button)
            return name.getBoundingClientRect().left
          })
          expect(starts).toBeGreaterThanOrEqual(12)
          await fits(page, phone)
        })

      test('names the machine, and says where the person is and where the others are', async ({
        page,
      }) => {
        await open(page, `header=worker&theme=${theme}`)
        await page
          .getByRole('button', { name: 'This machine: Machine A, Connected' })
          .click()
        const popover = page.getByRole('dialog', { name: 'Machine A' })
        await expect(popover).toContainText('You are here. Connected')
        await expect(popover).toContainText('127.0.0.1:49134')
        await expect(
          popover.getByRole('link', { name: /1 other machine 2 need you/ }),
        ).toHaveAttribute('href', 'https://cloud.example.com/account/machines')
        await fits(page, false)
      })

      test('without the worker is as before', async ({ page }) => {
        await open(page, `header=none&theme=${theme}`)
        await expect(shown(page)).toHaveText('chat + traces')
        await expect(page.locator('[data-phone-tabs]')).toHaveCount(0)
        await expect(
          page.getByRole('button', { name: /^Engine: / }),
        ).toHaveCount(phone ? 0 : 1)
      })
    })
  }
}
