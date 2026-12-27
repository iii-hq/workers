import { writeFile } from 'node:fs/promises'
import path from 'node:path'
import {
  expect,
  expectPassingResult,
  type HarnessStack,
  openSession,
  test,
} from './harness-stack'

/*
 * The row at the end of a chat, on the scripted stack of harness integration UI-080
 * (`console-waiting-row`) with the real shell beside it. The commands are the shell's own,
 * started as the harness starts them for the chat's agent; what the page shows of them
 * comes from `harness::waiting::list`, read again when the harness rings.
 */

/** Start a command of the chat that goes on until `file` is there. */
async function waitFor(stack: HarnessStack, jobId: string, listen = false) {
  const file = path.join(stack.ready.run_root, `${jobId}.go`)
  await start(stack, jobId, process.env.HARNESS_INTEGRATION_BIN ?? '', [
    'wait-for',
    ...(listen ? ['--listen'] : []),
    file,
  ])
  return () => writeFile(file, '')
}

function start(
  stack: HarnessStack,
  jobId: string,
  command: string,
  args: string[],
) {
  return stack.invoke('shell::exec_bg', {
    job_id: jobId,
    session_id: stack.ready.session.id,
    command,
    args,
  })
}

test.describe('what a chat waits for, with the real shell', () => {
  test.use({ scenario: 'console-waiting-row' })

  test('the end of the chat names a command, lets go of it when it ends, and stops one', async ({
    page,
    stack,
  }) => {
    const completed = stack.waitForTurnCompleted()
    await stack.send()
    expect(await completed).toMatchObject({ status: 'completed' })
    const row = page
      .locator(`[data-chat-session-id="${stack.ready.session.id}"]`)
      .locator('[data-thread-now]')

    // It ends by itself: nobody touches the page.
    const end = await waitFor(stack, 'ends')
    await openSession(page, stack)
    await expect(row).toContainText('Running · harness-integration')
    await end()
    await expect(row).toHaveCount(0)

    // A person stops one, and the job says so.
    await start(stack, 'stopped', 'sleep', ['300'])
    await openSession(page, stack)
    await expect(row).toContainText('Running · sleep')
    await row.getByRole('button', { name: 'Stop sleep' }).click()
    await expect(row).toHaveCount(0)
    const { job } = (await stack.invoke('shell::status', {
      job_id: 'stopped',
    })) as { job: Record<string, unknown> }
    expect(job).toMatchObject({ status: 'killed', stopped_by: 'person' })

    // One becomes a server: from then on only its own Stop in Details ends it.
    const listen = await waitFor(stack, 'web', true)
    await openSession(page, stack)
    // A server goes by its process's name, which Linux cuts after 15 letters.
    const stop = row.getByRole('button', { name: /^Stop harness-integra/ })
    await expect(stop).toHaveCount(1)
    await listen()
    await expect(stop).toHaveCount(0)
    await expect(row).toContainText('Running · harness-integra')
    await row.getByRole('button', { name: 'Details' }).click()
    await stop.click()
    await expect(row).toHaveCount(0)

    expectPassingResult(await stack.finish())
  })
})
