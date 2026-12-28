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
    // The samples reach it.
    const before = await machine.textContent()
    await expect
      .poll(() => machine.textContent(), { timeout: 15_000 })
      .not.toBe(before)

    await stop(worker)
    await expect(machine).toHaveCount(0)
  } finally {
    await stop(worker)
    await rm(home, { recursive: true, force: true })
  }
})
