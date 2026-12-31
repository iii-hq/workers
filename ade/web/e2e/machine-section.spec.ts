import { type ChildProcess, spawn } from 'node:child_process'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { expect, openSession, test } from './harness-stack'

/*
 * "Machine" in a chat's side panel, from the real `system` worker: its own
 * section, served to the console, with this machine's figures. The stack
 * doesn't run that worker, so the test starts it, and stops it to see the
 * section go.
 */
const SYSTEM_BIN = process.env.SYSTEM_BIN
test.skip(!SYSTEM_BIN, 'SYSTEM_BIN: the system worker')
test.use({ scenario: 'streamed-text' })

async function stop(worker: ChildProcess) {
  if (worker.exitCode !== null || worker.signalCode !== null) return
  const gone = new Promise((resolve) => worker.once('exit', resolve))
  worker.kill('SIGTERM')
  await gone
}

test('Machine is off until ticked, follows the worker, and goes with it', async ({
  page,
  stack,
}) => {
  const home = await mkdtemp(path.join(tmpdir(), 'iii-system-'))
  const config = path.join(home, 'system.yaml')
  await writeFile(config, 'idle_interval_ms: 1000\n')
  const worker = spawn(
    SYSTEM_BIN as string,
    ['--config', config, '--url', stack.ready.engine_url],
    { cwd: home, stdio: 'inherit' },
  )
  let filler: ChildProcess | undefined
  try {
    const ended = stack.waitForTurnCompleted()
    await stack.send()
    await ended
    await openSession(page, stack)
    // The panel is a drawer here, whatever else the workspace shows.
    await page.setViewportSize({ width: 390, height: 844 })
    await page.locator('[data-context-pane-button]').click()
    const machine = page.locator('section[aria-label="Machine"]')

    await page.getByRole('button', { name: 'Sections' }).click()
    const tick = page.getByRole('checkbox', { name: /^Machine/ })
    await expect(tick).not.toBeChecked()
    await expect(machine).toHaveCount(0)
    await tick.check()
    await page.keyboard.press('Escape')

    await expect(machine).toContainText(/Processor\d+%/)
    await expect(machine).toContainText(/Memory[\d.]+ .B of [\d.]+ .B/)
    await expect(machine).toContainText(/[\d.]+ .B left/)
    // The samples reach it: 3 GB more in use is a change no rounding hides.
    const memoryUsed = async () => {
      const text = (await machine.textContent()) ?? ''
      return Number(/Memory([\d.]+) GB of/.exec(text)?.[1])
    }
    const before = await memoryUsed()
    expect(before).toBeGreaterThan(0)
    filler = spawn(process.execPath, [
      '-e',
      'globalThis.held = Buffer.alloc(3e9, 1); setInterval(() => {}, 1000)',
    ])
    await expect
      .poll(memoryUsed, { timeout: 30_000 })
      .toBeGreaterThan(before + 1)

    await stop(worker)
    await expect(machine).toHaveCount(0)
  } finally {
    if (filler) await stop(filler)
    await stop(worker)
    await rm(home, { recursive: true, force: true })
  }
})
