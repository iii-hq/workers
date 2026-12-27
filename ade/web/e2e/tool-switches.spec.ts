import { expect, type Page, type TestInfo, test } from '@playwright/test'

/*
 * Settings › Chat › Skills and servers in a browser, over the in-memory engine
 * of e2e/tool-switches-harness. Run with `pnpm test:e2e:tool-switches`; the
 * pictures land beside the results. Nothing here reaches a live engine.
 */

declare global {
  interface Window {
    __TOOL_SWITCHES__: {
      calls: { functionId: string; input: Record<string, unknown> }[]
    }
  }
}

let sockets: string[] = []

test.beforeEach(async ({ page }) => {
  sockets = []
  page.on('websocket', (socket) => sockets.push(socket.url()))
})

test.afterEach(() => {
  expect(sockets).toEqual([])
})

const dialog = (page: Page) => page.locator('[data-tool-switches-dialog]')
const item = (page: Page, key: string) =>
  page.locator(`[data-tool-row="${key}"]`)

async function open(page: Page, query = '') {
  await page.goto(`/e2e/tool-switches-harness/index.html${query}`)
  await page.getByRole('button', { name: 'Open Skills and servers' }).click()
  await expect(dialog(page)).toBeVisible()
}

async function picture(page: Page, info: TestInfo, name: string) {
  const path = info.outputPath(`${name}.png`)
  await page.screenshot({ path, animations: 'disabled' })
  await info.attach(name, { path, contentType: 'image/png' })
}

const writes = (page: Page) =>
  page.evaluate(() =>
    window.__TOOL_SWITCHES__.calls
      .filter((c) => c.functionId === 'harness::chat-settings::set')
      .map((c) => c.input.patch),
  )

test('lists every name once, and switches one off by keyboard', async ({
  page,
}, info) => {
  await open(page)
  await expect(item(page, 'skills:review')).toHaveCount(1)
  await expect(item(page, 'skills:review')).toContainText(
    'From the kit iii/base and your home folder',
  )
  await expect(item(page, 'skills:old-notes')).toContainText('Not installed')
  // Off for all of iii: its switch says so, and can't be moved.
  const files = item(page, 'servers:files')
  await expect(files).toContainText(
    'Turned off on the MCP client page, for all of iii.',
  )
  await expect(files.getByRole('switch')).not.toBeChecked()
  await expect(files.getByRole('switch')).toBeDisabled()

  const linear = page.getByRole('switch', {
    name: 'linear-work, MCP server: on in every project',
  })
  await linear.focus()
  await page.keyboard.press('Space')
  await expect(linear).not.toBeChecked()
  expect(await writes(page)).toEqual([
    { tools: { servers: { 'linear-work': false } } },
  ])
  await picture(page, info, 'table')

  await item(page, 'skills:old-notes')
    .getByRole('button', { name: 'Remove the switch of the skill old-notes' })
    .click()
  await expect(item(page, 'skills:old-notes')).toHaveCount(0)

  await page.getByRole('searchbox').fill('changelog')
  await expect(page.locator('[data-tool-row]')).toHaveCount(1)
  await expect(item(page, 'skills:release')).toBeVisible()
})

test('says when a list is slow, a worker is missing or nothing is there', async ({
  page,
}, info) => {
  await open(page, '?skills=slow&servers=missing')
  await expect(dialog(page)).toContainText('Still reading the skills.')
  await expect(dialog(page)).toContainText(
    "The mcp-client worker isn't running",
  )
  await expect(page.getByRole('button', { name: 'Try again' })).toBeVisible()
  await picture(page, info, 'slow-and-missing')
})

test('shows nothing on a harness without the switches', async ({ page }) => {
  await page.goto('/e2e/tool-switches-harness/index.html?old')
  await expect(page.getByRole('heading', { name: 'Chat' })).toBeVisible()
  await expect
    .poll(() =>
      page.evaluate(() =>
        window.__TOOL_SWITCHES__.calls.some(
          (c) => c.functionId === 'harness::projects::list',
        ),
      ),
    )
    .toBe(true)
  await expect(page.locator('[data-tool-switches]')).toHaveCount(0)
})

test('fits a phone', async ({ page }, info) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await open(page, '?theme=light')
  await expect(item(page, 'skills:review')).toBeVisible()
  const wide = await page.evaluate(() =>
    [
      document.documentElement,
      ...document.querySelectorAll('[data-tool-switches-dialog] *'),
    ].some(
      (el) =>
        el.getBoundingClientRect().right > window.innerWidth + 1 ||
        document.documentElement.scrollWidth > window.innerWidth,
    ),
  )
  expect(wide).toBe(false)
  await picture(page, info, 'phone')
})
