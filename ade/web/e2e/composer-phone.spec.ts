import { expect, type Page, test } from '@playwright/test'
import { buildFixture, type FixtureFiles, serveFixture } from './fixture-page'

// A phone's message box is one line until somebody writes in it. It must never
// move under a finger, which only a browser with touch can show.
const ADE = 'http://ade.test'

test.describe.configure({ mode: 'default' })
test.use({
  channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL,
  video: 'off',
  viewport: { width: 390, height: 844 },
  hasTouch: true,
})

let files: FixtureFiles

test.beforeAll(async () => {
  test.setTimeout(240_000)
  files = await buildFixture('composer-phone')
})

const field = (page: Page) => page.getByLabel('message composer')
const card = (page: Page) => page.locator('.composer-card')
const button = (page: Page, name: string | RegExp) =>
  card(page).getByRole('button', { name })
const height = async (page: Page) => (await card(page).boundingBox())?.height
const folded = (page: Page) => page.locator('[data-composer-folded]')
const conversation = (page: Page) => page.getByTestId('conversation')

for (const [box, search] of [
  ['the message box', ''],
  ['the rich message box', '?rich'],
])
  test.describe(box, () => {
    test.beforeEach(async ({ page }) => {
      await serveFixture(page, ADE, files)
      await page.goto(`${ADE}/${search}`)
      await expect(field(page)).toBeVisible()
      await page.evaluate(() => document.fonts.ready)
    })

    test('is one line while nobody writes, and opens with a tap', async ({
      page,
    }) => {
      await expect(folded(page)).toHaveCount(1)
      expect(await height(page)).toBeLessThanOrEqual(56)
      await expect(button(page, /^model/)).toHaveCount(0)

      await field(page).tap()
      await expect(folded(page)).toHaveCount(0)
      await expect(button(page, /^model/)).toBeVisible()
      await expect(button(page, 'Permissions: Manual')).toBeVisible()
      await expect(field(page)).toBeFocused()
    })

    test('a tap on its own buttons lands, and moves nothing', async ({
      page,
    }) => {
      await field(page).tap()
      await expect(button(page, /^model/)).toBeVisible()
      // The height eases to its new value first.
      await expect.poll(() => height(page)).toBeGreaterThan(80)
      const before = await button(page, 'Dictate').boundingBox()
      // What iOS does on the way to a button: the field loses the focus first.
      await field(page).evaluate((el) => (el as HTMLElement).blur())
      await expect(folded(page)).toHaveCount(0)
      expect(await button(page, 'Dictate').boundingBox()).toEqual(before)
      await button(page, 'Dictate').tap()
      await expect(button(page, 'Dictate')).toHaveAttribute('data-presses', '1')
      await expect(folded(page)).toHaveCount(0)
    })

    test('a tap on a button leaves the caret, and so the keyboard, alone', async ({
      page,
    }) => {
      await field(page).tap()
      await expect(field(page)).toBeFocused()
      await button(page, 'Dictate').tap()
      await expect(button(page, 'Dictate')).toHaveAttribute('data-presses', '1')
      await expect(field(page)).toBeFocused()
    })

    test('folds with a tap on the conversation, and not with text in it', async ({
      page,
    }) => {
      await field(page).tap()
      await expect(folded(page)).toHaveCount(0)
      await conversation(page).tap({ position: { x: 200, y: 200 } })
      await expect(folded(page)).toHaveCount(1)

      await field(page).tap()
      await field(page).pressSequentially('Add a test')
      await conversation(page).tap({ position: { x: 200, y: 200 } })
      await expect(folded(page)).toHaveCount(0)
      await expect(field(page)).toHaveText('Add a test')
    })

    test('the microphone gives its place to Send, and gets it back', async ({
      page,
    }) => {
      await field(page).tap()
      await expect(button(page, 'Dictate')).toBeVisible()
      await expect(button(page, 'send message')).toBeHidden()
      await field(page).pressSequentially('Add a test')
      await expect(button(page, 'send message')).toBeVisible()
      await expect(button(page, 'Dictate')).toBeHidden()
      await button(page, 'send message').tap()
      await expect(page.getByTestId('sent')).toHaveText('Add a test')
      await expect(button(page, 'Dictate')).toBeVisible()
    })

    test("without a microphone the place is Send's alone", async ({ page }) => {
      await page.evaluate(() =>
        (
          window as unknown as { showMicrophone(on: boolean): void }
        ).showMicrophone(false),
      )
      await expect(button(page, 'send message')).toBeVisible()
      await field(page).tap()
      await expect(button(page, 'send message')).toBeVisible()
      await expect(button(page, 'Dictate')).toHaveCount(0)
    })

    test('a microphone that records keeps its button, also with words in the box', async ({
      page,
    }) => {
      await field(page).tap()
      await page.evaluate(() =>
        document
          .querySelector('.voice-composer-action')
          ?.setAttribute('data-recording', ''),
      )
      await field(page).pressSequentially('Add')
      await expect(button(page, 'send message')).toBeVisible()
      await expect(button(page, 'Dictate')).toBeVisible()
    })

    test('Full is in sight on the folded line too', async ({ page }) => {
      await expect(button(page, /^Permissions/)).toHaveCount(0)
      await page.evaluate(() =>
        (
          window as unknown as { setPermissions(mode: string): void }
        ).setPermissions('full'),
      )
      await expect(folded(page)).toHaveCount(1)
      await expect(button(page, 'Permissions: Full')).toBeVisible()
    })

    test('whatever a finger can press is 44 px, folded and open', async ({
      page,
    }) => {
      test.skip(
        !(await page.evaluate(() => matchMedia('(pointer: coarse)').matches)),
        'this browser reports a mouse',
      )
      const small = () =>
        card(page).evaluate((el) =>
          [...el.querySelectorAll('button')]
            .filter((one) => one.getClientRects().length > 0)
            .map((one) => {
              const { width, height } = one.getBoundingClientRect()
              return { name: one.getAttribute('aria-label'), width, height }
            })
            .filter(({ width, height }) => width < 44 || height < 44),
        )
      expect(await small()).toEqual([])
      await field(page).tap()
      await expect(button(page, /^model/)).toBeVisible()
      expect(await small()).toEqual([])
    })
  })
