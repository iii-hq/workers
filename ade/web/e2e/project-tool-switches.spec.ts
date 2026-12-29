import type { Page } from '@playwright/test'
import { expect, openSession, test } from './harness-stack'

/*
 * The project dialog's "Only in this project" in a real console: both writes
 * cross the engine to the real harness and are read back from there. Slow and
 * failing answers are tool-switches.spec.ts's, over a made-up engine.
 */
const SKILL = 'pull-review'

test.use({ scenario: 'streamed-text' })

async function openProject(page: Page) {
  await page.evaluate(() => {
    window.location.hash = '#/configuration'
  })
  await page.getByRole('button', { name: 'Edit project Payments' }).click()
  const dialog = page.getByRole('dialog', { name: 'Edit project' })
  await expect(dialog.locator('[data-project-tools]')).toBeVisible()
  return dialog
}

test('a skill only in one project is on there and off everywhere else', async ({
  page,
  stack,
}, info) => {
  await stack.invoke('directory::skills::create', {
    id: `harness/${SKILL}`,
    content: `---\nname: ${SKILL}\ndescription: Reviews a pull request\n---\nRead the whole diff first.\n`,
  })
  await stack.invoke('harness::projects::create', {
    name: 'Payments',
    color: 'teal',
    folders: [stack.ready.run_root],
  })
  await page.setViewportSize({ width: 1280, height: 900 })
  await openSession(page, stack)

  let dialog = await openProject(page)
  const part = () => dialog.locator('[data-project-tools]')
  await expect(part()).toContainText('Same as everywhere.')
  await dialog.getByRole('button', { name: 'Show skills and servers' }).click()
  await page.getByRole('combobox', { name: `${SKILL}, skill` }).click()
  await page.getByRole('option', { name: 'Only in this project' }).click()
  await expect(part()).toContainText(
    'Saving switches it off in every other project',
  )
  await page.screenshot({ path: info.outputPath('only-in-this-project.png') })
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(dialog).toHaveCount(0)

  const { projects } = (await stack.invoke('harness::projects::list', {
    version: 2,
  })) as { projects: { name: string; tools?: unknown }[] }
  expect(projects.find(({ name }) => name === 'Payments')?.tools).toEqual({
    skills: { [SKILL]: true },
    servers: {},
  })
  expect(await stack.invoke('harness::chat-settings::get', {})).toMatchObject({
    tools: { skills: { [SKILL]: false } },
  })

  // Read anew, the dialog says what the harness has.
  await page.reload()
  dialog = await openProject(page)
  await expect(part()).toContainText('1 skill has its own switch here.')
  await dialog.getByRole('button', { name: 'Show skills and servers' }).click()
  await expect(
    page.getByRole('combobox', { name: `${SKILL}, skill` }),
  ).toContainText('On here')
  await page.screenshot({ path: info.outputPath('read-back.png') })
})
