/**
 * Takes a picture of a scene and says what is wrong with it:
 * `node e2e/phone-harness/shot.mjs out.png --scene chat --theme dark`.
 * The options are in README.md.
 */
import { existsSync, mkdirSync, readdirSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { chromium } from '@playwright/test'

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    scene: { type: 'string', default: 'list' },
    chat: { type: 'string' },
    theme: { type: 'string', default: 'light' },
    size: { type: 'string', default: '390x664' },
    touch: { type: 'boolean', default: false },
    speed: { type: 'string' },
    do: { type: 'string', multiple: true, default: [] },
    wait: { type: 'string', default: '500' },
    url: { type: 'string', default: 'http://127.0.0.1:4190/' },
    asked: { type: 'boolean', default: false },
    all: { type: 'boolean', default: false },
  },
})
// `--do a b c`: the steps after the first arrive as positionals.
const [out, ...more] = positionals
const steps = [...values.do, ...more]
if (!out) {
  console.error(
    'usage: node e2e/phone-harness/shot.mjs <out.png | --all folder> [--scene chat] [--theme dark] [--size 390x664] [--do "click:Back" ...]',
  )
  process.exit(2)
}

/** Playwright's own Chromium, else Google Chrome, else one it left behind. */
async function launch() {
  if (existsSync(chromium.executablePath())) return chromium.launch()
  const chrome = await chromium.launch({ channel: 'chrome' }).catch(() => null)
  if (chrome) return chrome
  const cache =
    process.platform === 'darwin'
      ? join(homedir(), 'Library/Caches/ms-playwright')
      : join(homedir(), '.cache/ms-playwright')
  const builds = existsSync(cache)
    ? readdirSync(cache)
        .filter((name) => /^chromium-\d+$/.test(name))
        .sort((a, b) => Number(b.slice(9)) - Number(a.slice(9)))
    : []
  for (const build of builds)
    for (const file of [
      'chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing',
      'chrome-mac-x64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing',
      'chrome-mac/Chromium.app/Contents/MacOS/Chromium',
      'chrome-linux64/chrome',
      'chrome-linux/chrome',
    ]) {
      const executablePath = join(cache, build, file)
      if (existsSync(executablePath)) return chromium.launch({ executablePath })
    }
  throw new Error('No browser. Run: pnpm exec playwright install chromium')
}

/** Waits until nothing in the page changed for `quiet` ms, at most `limit`. */
const settle = (page, limit, quiet) =>
  page.evaluate(
    ([most, still]) =>
      new Promise((done) => {
        let timer = setTimeout(finish, still)
        const last = setTimeout(finish, most)
        const watch = new MutationObserver(() => {
          clearTimeout(timer)
          timer = setTimeout(finish, still)
        })
        function finish() {
          clearTimeout(last)
          watch.disconnect()
          done(undefined)
        }
        watch.observe(document.body, { childList: true, subtree: true })
      }),
    [limit, quiet],
  )

/** What a person would point at with these words. */
async function find(page, words) {
  const label = words.replace(/^aria-label=/, '')
  const exact = { name: label, exact: true }
  const tries = [
    page.locator(`[aria-label=${JSON.stringify(label)}]`),
    ...(words.startsWith('aria-label=')
      ? []
      : [
          ...['button', 'link', 'tab', 'menuitem', 'option', 'switch'].map(
            (role) => page.getByRole(role, exact),
          ),
          page.getByText(label, { exact: true }),
          page.getByRole('button', { name: label }),
          page.getByText(label),
        ]),
  ]
  for (let round = 0; round < 15; round++) {
    for (const found of tries)
      for (const one of await found.all())
        if (await one.isVisible().catch(() => false)) return one
    await page.waitForTimeout(100)
  }
  const names = await page
    .locator('button, a, [role], input, textarea')
    .filter({ visible: true })
    .evaluateAll((nodes) => [
      ...new Set(
        nodes
          .map((node) => node.ariaLabel || node.innerText?.split('\n')[0])
          .filter(Boolean),
      ),
    ])
  throw new Error(
    `nothing visible is called "${label}". There is: ${names.join(' | ')}`,
  )
}

async function run(page, touch, step) {
  const at = step.indexOf(':')
  const [kind, rest] = [step.slice(0, at), step.slice(at + 1)]
  const press = (target) => (touch ? target.tap() : target.click())
  if (kind === 'click') await press(await find(page, rest))
  else if (kind === 'css')
    await press(page.locator(rest).filter({ visible: true }).first())
  else if (kind === 'type') await page.keyboard.type(rest)
  else if (kind === 'press') await page.keyboard.press(rest)
  else if (kind === 'wait') await page.waitForTimeout(Number(rest))
  else if (kind === 'scroll') {
    const cut = rest.lastIndexOf(':')
    await page
      .locator(rest.slice(0, cut))
      .first()
      .evaluate((node, dy) => node.scrollBy(0, dy), Number(rest.slice(cut + 1)))
  } else if (kind === 'long') {
    const target = await find(page, rest)
    await target.scrollIntoViewIfNeeded()
    const box = await target.boundingBox()
    const point = { x: box.x + box.width / 2, y: box.y + box.height / 2 }
    if (touch) {
      const cdp = await page.context().newCDPSession(page)
      const send = (type, touchPoints) =>
        cdp.send('Input.dispatchTouchEvent', { type, touchPoints })
      await send('touchStart', [point])
      await page.waitForTimeout(750)
      await send('touchEnd', [])
    } else {
      await page.mouse.click(point.x, point.y, { button: 'right' })
    }
  } else throw new Error(`unknown step "${step}"`)
  await settle(page, 1_500, 350)
}

/**
 * The controls a finger can hit in less than 44×44 CSS px, and whatever makes
 * the document scroll sideways. Each control is measured by where a touch
 * lands on it, so a hit area of a pseudo element or a label counts, and a part
 * covered by a neighbour does not. What only the scrolling cut off, at the
 * list's edge or under a bar that floats, counts in full.
 */
const audit = (page) =>
  page.evaluate(() => {
    const SELECTOR =
      'button, a[href], input:not([type=hidden]), select, textarea, summary, [contenteditable=true], [role=button], [role=link], [role=tab], [role=menuitem], [role=menuitemradio], [role=menuitemcheckbox], [role=option], [role=switch], [role=checkbox], [role=radio], [role=slider]'
    const { innerWidth: width, innerHeight: height } = window
    const small = []
    for (const node of document.querySelectorAll(SELECTOR)) {
      const box = node.getBoundingClientRect()
      const style = getComputedStyle(node)
      if (box.width < 1 || box.height < 1 || style.visibility !== 'visible')
        continue
      if (node.disabled || style.pointerEvents === 'none') continue
      // A link inside a sentence keeps the height of its line.
      if (node.tagName === 'A' && style.display === 'inline') continue
      const x = box.left + box.width / 2
      const y = box.top + box.height / 2
      if (x < 0 || y < 0 || x >= width || y >= height) continue
      const mine = (px, py) => {
        const hit = document.elementFromPoint(px, py)
        return (
          hit !== null &&
          (node.contains(hit) ||
            (hit.closest('label')?.control ?? null) === node)
        )
      }
      if (!mine(x, y)) continue
      let scroller = node.parentElement
      while (
        scroller &&
        !/auto|scroll/.test(getComputedStyle(scroller).overflowY)
      )
        scroller = scroller.parentElement
      /** Whether scrolling alone would uncover this point. */
      const scrolledUnder = (px, py) => {
        if (px < box.left || px > box.right || py < box.top || py > box.bottom)
          return false
        const hit = document.elementFromPoint(px, py)
        if (!scroller || !hit) return false
        if (!scroller.contains(hit)) return true
        for (
          let over = hit;
          over && over !== scroller;
          over = over.parentElement
        )
          if (/sticky|fixed/.test(getComputedStyle(over).position))
            return !over.contains(node)
        return false
      }
      const reach = (dx, dy) => {
        let n = 1
        while (n < 23) {
          const px = x + dx * n
          const py = y + dy * n
          // Past the edge of the screen there is nothing to ask: trust the box.
          if (px < 0 || py < 0 || px >= width || py >= height)
            return Math.max(n, dx ? box.width / 2 : box.height / 2)
          if (!mine(px, py)) {
            if (scrolledUnder(px, py))
              return Math.max(n, dx ? box.width / 2 : box.height / 2)
            break
          }
          n += 1
        }
        return n
      }
      const w = Math.round(Math.max(box.width, reach(-1, 0) + reach(1, 0) - 1))
      const h = Math.round(reach(0, -1) + reach(0, 1) - 1)
      if (w >= 44 && h >= 43) continue
      const name = (
        node.getAttribute('aria-label') ||
        node.textContent ||
        node.getAttribute('placeholder') ||
        ''
      )
        .replace(/\s+/g, ' ')
        .trim()
        .slice(0, 48)
      small.push(`${w}×${h} ${node.tagName.toLowerCase()} "${name}"`)
    }
    const over = document.documentElement.scrollWidth - width
    const wide =
      over <= 0
        ? []
        : [...document.querySelectorAll('body *')]
            .filter((node) => {
              const box = node.getBoundingClientRect()
              return box.width > 0 && box.right > width + 1
            })
            .slice(0, 5)
            .map(
              (node) =>
                `${node.tagName.toLowerCase()}.${String(node.getAttribute('class') ?? '').slice(0, 60)}`,
            )
    return { small, over, wide }
  })

async function shoot(browser, file, { scene, theme, size, chat, steps }) {
  const [width, height] = size.split('x').map(Number)
  const touch = width < 720 || values.touch
  const context = await browser.newContext({
    viewport: { width, height },
    deviceScaleFactor: touch ? 2 : 1,
    hasTouch: touch,
    isMobile: touch,
    colorScheme: theme,
  })
  const page = await context.newPage()
  // Somebody else's edit must not reload the page between two steps: this
  // page hears nothing from Vite after it is connected.
  await page.routeWebSocket(/.*/, (socket) =>
    socket.send(JSON.stringify({ type: 'connected' })),
  )
  const errors = []
  const warnings = []
  page.setDefaultTimeout(5_000)
  page.on('pageerror', (error) =>
    errors.push(error.stack || error.message || String(error)),
  )
  page.on('console', (message) => {
    if (message.type() === 'error') warnings.push(message.text())
  })
  page.on('response', async (response) => {
    if (response.status() < 500) return
    const why = /"message":"((?:[^"\\]|\\.)*)"/.exec(
      await response.text().catch(() => ''),
    )?.[1]
    errors.push(`${new URL(response.url()).pathname}: ${why ?? 'HTTP 500'}`)
  })
  const url = new URL(values.url)
  const wanted = { scene, theme, chat, speed: values.speed }
  for (const [name, value] of Object.entries(wanted))
    if (value) url.searchParams.set(name, value)
  let failed
  try {
    await page.goto(url.href)
    for (let waited = 0, tries = 1; ; waited += 100) {
      const up = await page.evaluate(
        () =>
          Boolean(window.__PHONE_HARNESS__) &&
          Boolean(document.getElementById('root')?.textContent?.trim()),
      )
      if (up) break
      // src half way through somebody's edit does not load at all: try again
      // for a while before saying so.
      if (errors.length > 0 && waited > 2_000) {
        if (tries === 6)
          throw new Error('the page does not load: src is broken right now')
        await page.waitForTimeout(3_000)
        errors.length = 0
        warnings.length = 0
        await page.reload()
        waited = 0
        tries += 1
      }
      if (waited > 60_000) throw new Error('the page stays empty')
      await page.waitForTimeout(100)
    }
    // What the app learns after its first paint, such as an account's limit.
    await page.waitForTimeout(
      await page.evaluate(() => window.__PHONE_HARNESS__?.shows ?? 0),
    )
    await settle(page, 5_000, 900)
    for (const step of steps) await run(page, touch, step)
  } catch (error) {
    // Playwright's first line, and what lay over the control if anything did.
    const over = /(<[^>]{0,160})[^\n]*intercepts pointer events/.exec(
      error.message,
    )
    failed =
      error.message.split('\n')[0] + (over ? `\n  under ${over[1]}…` : '')
  }
  await page.waitForTimeout(Number(values.wait))
  mkdirSync(dirname(resolve(file)), { recursive: true })
  await page.screenshot({ path: file })
  const asked = await page
    .evaluate(() => window.__PHONE_HARNESS__?.asked() ?? [])
    .catch(() => [])
  const found = await audit(page).catch(() => ({
    small: [],
    over: 0,
    wide: [],
  }))
  await context.close()

  const list = (title, rows) => {
    if (rows.length > 0) console.log(`${title}\n  ${rows.join('\n  ')}`)
  }
  console.log(`${file}  ${scene} ${theme} ${size}`)
  if (failed) console.log(`FAILED: ${failed}`)
  list('page errors:', errors)
  list('console errors:', [
    ...new Set(warnings.map((text) => text.split('\n').slice(0, 2).join(' '))),
  ])
  if (touch) list('smaller than 44×44:', found.small)
  if (found.over > 0)
    list(`the page scrolls sideways by ${found.over} px:`, found.wide)
  if (values.asked) list('not registered:', asked)
  return !failed && errors.length === 0
}

const browser = await launch()
let good = true
try {
  if (values.all) {
    const page = await browser.newPage()
    await page.goto(values.url)
    await page.waitForFunction(() => window.__PHONE_HARNESS__)
    const scenes = await page.evaluate(() => window.__PHONE_HARNESS__.scenes)
    await page.close()
    for (const scene of scenes)
      for (const size of ['390x664', '1440x900'])
        good =
          (await shoot(browser, join(out, `${scene}-${size}.png`), {
            scene,
            theme: values.theme,
            size,
            steps: [],
          })) && good
  } else {
    good = await shoot(browser, out, { ...values, steps })
  }
} finally {
  await browser.close()
}
process.exit(good ? 0 : 1)
