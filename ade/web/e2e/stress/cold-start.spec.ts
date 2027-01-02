/**
 * Cold start test and startup limit — `pnpm test:cold-start`.
 *
 * Opens the built console, served by the real `ade` binary, with as many
 * worker page files as 89 installed workers bring, and measures two visits:
 *   first   a browser that has never seen this console
 *   again   the same browser, nothing changed on the server
 *
 * The limits are on what the server had to send: files, bytes, worker page
 * files, and how many of those waited for the one before. A busy machine only
 * moves the order of the worker files a little, which those limits leave room
 * for, so they fail a pull request. The times are reported with their spread
 * and never fail one.
 *
 * `COLD_START_BASE_ADE_BIN` adds a second build: the two are opened in turns
 * on this machine (old new, new old, …), so drift lands on both.
 */

import { mkdirSync, writeFileSync } from 'node:fs'
import { mkdtemp, rm } from 'node:fs/promises'
import path from 'node:path'
import { type BrowserContext, expect, type Page, test } from '@playwright/test'
import { FIXTURE_SCRIPTS } from './cold-start-fixture'
import {
  type ColdStartStack,
  LATENCY_MS,
  type ServedFile,
  startColdStartStack,
} from './cold-start-stack'

declare global {
  interface Window {
    /** One entry per fixture script whose setup ran. */
    __coldStart?: { id: string; at: number }[]
  }
}

const ROUNDS =
  Math.max(1, Number.parseInt(process.env.STRESS_REPEAT ?? '3', 10)) || 3
const BASELINE = process.env.STRESS_BASELINE === '1'
const REPORT_DIR = path.resolve(
  process.env.CONSOLE_STRESS_ARTIFACTS_DIR ??
    path.join(import.meta.dirname, '../../../../target/console-stress'),
)

type Visit = 'first' | 'again'
type Figure =
  | 'files'
  | 'appKilobytes'
  | 'workerFiles'
  | 'workerKilobytes'
  | 'workerFilesInARow'
  | 'workerFilesAhead'

/**
 * The startup limit. The made-up workers never change, so the worker figures
 * move only with how the console loads them and with the page files the ADE
 * and the engine ship themselves. `appKilobytes` has about 5% of room for
 * ordinary work on the app, `workerFilesInARow` a few files for a slow
 * machine. Lower a limit with every change that makes opening the console
 * cheaper; raise one only for something every visit should pay for.
 */
const LIMITS: Record<Visit, Record<Figure, number>> = {
  first: {
    files: 155,
    appKilobytes: 1_950,
    workerFiles: 129,
    workerKilobytes: 4_800,
    workerFilesInARow: 50,
    workerFilesAhead: 60,
  },
  again: {
    files: 10,
    appKilobytes: 12,
    // Nothing changed, so the browser has them all.
    workerFiles: 0,
    workerKilobytes: 0,
    workerFilesInARow: 0,
    workerFilesAhead: 0,
  },
}

type Sample = Record<Figure, number> & {
  /** First text or image on screen. */
  paintMs: number
  /** The first made-up worker page's setup has run. */
  firstPageMs: number
  /** The last worker page's setup has run. */
  readyMs: number
  served: ServedFile[]
}

/**
 * The longest run of files that each started after the one before had
 * finished: what the wait grows with, whatever the connection.
 */
function inARow(files: ServedFile[]): number {
  let count = 0
  let free = Number.NEGATIVE_INFINITY
  for (const file of [...files].sort((a, b) => a.end - b.end)) {
    if (file.start < free) continue
    count++
    free = file.end
  }
  return count
}

/**
 * Worker files sent before the last `/vendor/` one, the shared code worker
 * pages import: what stands in front of a page that needs it, and of anything
 * else the console asks for meanwhile. The sheets are always among them.
 */
function aheadOfVendor(files: ServedFile[]): number {
  const vendor = files.filter((file) => file.path.startsWith('/vendor/'))
  expect(vendor, 'the shared code of worker pages is asked for').not.toEqual([])
  const last = Math.max(...vendor.map((file) => file.end))
  return files.filter((file) => file.path.startsWith('/ui/') && file.end < last)
    .length
}

const kilobytes = (files: ServedFile[]) =>
  Math.round(files.reduce((sum, file) => sum + file.bytes, 0) / 1_000)

/**
 * Open the console and wait until every worker page is set up. Returns the
 * page failures, which go on being collected.
 */
async function visitPage(page: Page, stack: ColdStartStack): Promise<string[]> {
  const failures: string[] = []
  page.on('console', (message) => {
    if (message.type() === 'error' && message.text().startsWith('[iii-ui]'))
      failures.push(message.text())
  })
  await page.goto(stack.url)
  await expect
    .poll(
      async () => ({
        failures,
        scripts: await page.evaluate(() => window.__coldStart?.length ?? 0),
      }),
      { message: 'every worker page is set up', timeout: 60_000 },
    )
    .toEqual({ failures: [], scripts: FIXTURE_SCRIPTS })
  return failures
}

async function visit(
  context: BrowserContext,
  stack: ColdStartStack,
): Promise<Sample> {
  stack.take()
  const page = await context.newPage()
  const failures = await visitPage(page, stack)
  const times = await page.evaluate(async () => {
    // The service worker fetches the shell once more when it installs.
    await Promise.race([
      navigator.serviceWorker.ready,
      new Promise((_, reject) =>
        setTimeout(
          () => reject(new Error('the service worker did not install')),
          20_000,
        ),
      ),
    ])
    return {
      paintMs: performance.getEntriesByName('first-contentful-paint')[0]
        .startTime,
      firstPageMs: Math.min(...(window.__coldStart ?? []).map(({ at }) => at)),
      readyMs: Math.max(...(window.__coldStart ?? []).map(({ at }) => at)),
    }
  })
  await stack.idle()
  expect(failures, 'no worker page fails after startup either').toEqual([])
  const files = stack.take()
  await page.close()
  const failed = files.filter(({ status }) => status !== 200 && status !== 304)
  expect(failed, 'every file is served').toEqual([])
  const workerFiles = files.filter((file) => file.path.startsWith('/ui/'))
  const appFiles = files.filter((file) => !file.path.startsWith('/ui/'))
  return {
    files: files.length,
    appKilobytes: kilobytes(appFiles),
    workerFiles: workerFiles.length,
    workerKilobytes: kilobytes(workerFiles),
    workerFilesInARow: inARow(workerFiles),
    workerFilesAhead: aheadOfVendor(files),
    paintMs: Math.round(times.paintMs),
    firstPageMs: Math.round(times.firstPageMs),
    readyMs: Math.round(times.readyMs),
    served: files,
  }
}

function spread(values: number[]) {
  const sorted = [...values].sort((a, b) => a - b)
  return {
    median: sorted[Math.floor(sorted.length / 2)],
    min: sorted[0],
    max: sorted[sorted.length - 1],
  }
}

function required(name: string): string {
  const value = process.env[name]
  if (!value) throw new Error(`${name} is not set (see e2e/stress/README.md)`)
  return path.resolve(value)
}

test('opening the console stays within the startup limit', async ({
  playwright,
  launchOptions,
}) => {
  const engineBin = required('III_ENGINE_BIN')
  const builds = [
    ...(process.env.COLD_START_BASE_ADE_BIN
      ? [{ name: 'base', adeBin: required('COLD_START_BASE_ADE_BIN') }]
      : []),
    { name: 'this', adeBin: required('COLD_START_ADE_BIN') },
  ]
  const samples = builds.map(() => ({
    first: [] as Sample[],
    again: [] as Sample[],
  }))
  const stacks: ColdStartStack[] = []
  try {
    for (const { name, adeBin } of builds) {
      stacks.push(
        await startColdStartStack({
          engineBin,
          adeBin,
          logDir: path.join(REPORT_DIR, 'cold-start-logs', name),
        }),
      )
    }
    for (let round = 0; round < ROUNDS; round++) {
      const order = builds.map((_, i) => i)
      if (round % 2 === 1) order.reverse()
      for (const i of order) {
        // A profile on disk, as a person's browser has: its HTTP cache and
        // service worker outlive the page.
        const profile = await mkdtemp(path.join(stacks[i].dir, 'profile-'))
        const context = await playwright.chromium.launchPersistentContext(
          profile,
          { ...launchOptions, viewport: { width: 1440, height: 900 } },
        )
        try {
          samples[i].first.push(await visit(context, stacks[i]))
          samples[i].again.push(await visit(context, stacks[i]))
        } finally {
          await context.close()
          await rm(profile, { recursive: true, force: true })
        }
      }
    }
  } finally {
    await Promise.all(stacks.map((stack) => stack.stop()))
  }

  const rows = builds.flatMap(({ name }, i) =>
    (['first', 'again'] as const).map((kind) => {
      const of = (figure: Exclude<keyof Sample, 'served'>) =>
        spread(samples[i][kind].map((sample) => sample[figure]))
      return {
        build: name,
        visit: kind,
        files: of('files'),
        appKilobytes: of('appKilobytes'),
        workerFiles: of('workerFiles'),
        workerKilobytes: of('workerKilobytes'),
        workerFilesInARow: of('workerFilesInARow'),
        workerFilesAhead: of('workerFilesAhead'),
        paintMs: of('paintMs'),
        firstPageMs: of('firstPageMs'),
        readyMs: of('readyMs'),
        // What the last round was sent, largest first: where a limit went.
        served: samples[i][kind][ROUNDS - 1].served
          .map(({ path: name, bytes, status }) => ({ name, bytes, status }))
          .sort((a, b) => b.bytes - a.bytes),
      }
    }),
  )
  mkdirSync(REPORT_DIR, { recursive: true })
  const report = path.join(REPORT_DIR, 'cold-start.json')
  writeFileSync(
    report,
    JSON.stringify(
      {
        at: new Date().toISOString(),
        rounds: ROUNDS,
        latencyMs: LATENCY_MS,
        limits: LIMITS,
        rows,
      },
      null,
      2,
    ),
  )
  const show = ({ median, min, max }: ReturnType<typeof spread>) =>
    min === max ? median : `${median} (${min}–${max})`
  console.table(
    rows.map((row) => ({
      build: row.build,
      visit: row.visit,
      files: show(row.files),
      'app kB': show(row.appKilobytes),
      'worker files': show(row.workerFiles),
      'worker kB': show(row.workerKilobytes),
      'in a row': show(row.workerFilesInARow),
      'ahead of vendor': show(row.workerFilesAhead),
      'paint ms': show(row.paintMs),
      'first page ms': show(row.firstPageMs),
      'ready ms': show(row.readyMs),
    })),
  )
  console.log(`${LATENCY_MS} ms added to every file by the test`)
  console.log(`cold start report → ${report}`)

  if (BASELINE) return
  for (const row of rows.filter(({ build }) => build === 'this')) {
    for (const [figure, limit] of Object.entries(LIMITS[row.visit])) {
      const { median } = row[figure as Figure]
      expect
        .soft(
          median,
          `${row.visit} visit, ${figure}: ${median} > limit ${limit}`,
        )
        .toBeLessThanOrEqual(limit)
    }
  }
})

/** Functions a console with many workers lists: about 1.5 MB as one list. */
const FUNCTIONS = 7_000
/** Workers that start while the page is open, one after another. */
const STARTING_WORKERS = 5
/**
 * How often the page may ask for every function. Opening it does so once, for
 * the Traces pane and after everything else, although the page's own handlers
 * change the list several times meanwhile. A worker that starts brings none.
 */
const WHOLE_LISTS = { first: 1, again: 1, startingWorkers: 0 }
/** kB the page receives over the engine socket, for less than one more list. */
const SOCKET_LIMITS = { first: 2_300, again: 2_300, startingWorkers: 200 }

/** Whether a frame asks the engine for all its functions, not for a few. */
function asksForWholeList(frame: string | Buffer): boolean {
  const text = String(frame)
  if (!text.includes('"engine::functions::list"')) return false
  const { type, data } = JSON.parse(text) as {
    type?: string
    data?: Record<string, unknown> | null
  }
  const narrowed = ['prefix', 'search', 'worker', 'workers']
  return type === 'invokefunction' && !narrowed.some((key) => data?.[key])
}

test('the open page does not read the whole function list several times', async ({
  page,
}) => {
  const stack = await startColdStartStack({
    engineBin: required('III_ENGINE_BIN'),
    adeBin: required('COLD_START_ADE_BIN'),
    logDir: path.join(REPORT_DIR, 'cold-start-logs', 'functions'),
  })
  let wholeLists = 0
  page.on('websocket', (socket) => {
    socket.on('framesent', ({ payload }) => {
      if (asksForWholeList(payload)) wholeLists++
    })
  })
  const kB: Record<string, number> = {}
  const lists: Record<string, number> = {}
  /** What came since the last step, under this step's name. */
  const note = (step: string) => {
    kB[step] = Math.round(stack.takeSocketBytes() / 1_000)
    lists[step] = wholeLists
    wholeLists = 0
  }
  const open = async () => {
    stack.takeSocketBytes()
    await visitPage(page, stack)
    // What the page still reads once its workers' pages are set up.
    await page.waitForTimeout(4_000)
  }
  try {
    for (let i = 0; i < FUNCTIONS; i++) {
      stack.registerFunction(`cold-start::made-up-${i}`)
    }
    // Registered, and the event about it is out, before the page opens.
    await page.waitForTimeout(1_000)
    await open()
    note('first')
    await open()
    note('again')
    for (let i = 0; i < STARTING_WORKERS; i++) {
      stack.registerFunction(`cold-start::late-${i}`)
      // Longer than the engine folds changes, and than the page settles.
      await page.waitForTimeout(2_000)
    }
    note('startingWorkers')
    console.log('kB over the engine socket:', kB, 'whole lists:', lists)
    if (BASELINE) return
    for (const [step, limit] of Object.entries(SOCKET_LIMITS)) {
      expect.soft(kB[step], `${step}, in kB`).toBeLessThanOrEqual(limit)
    }
    for (const [step, limit] of Object.entries(WHOLE_LISTS)) {
      expect
        .soft(lists[step], `${step}, whole lists`)
        .toBeLessThanOrEqual(limit)
    }
  } finally {
    await stack.stop()
  }
})
