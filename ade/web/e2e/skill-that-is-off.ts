import { expect, type Locator } from '@playwright/test'
import type { HarnessStack } from './harness-stack'

const REVIEW = 'harness/pull-review'

/** A skill that is off in every project, before a menu has read the list. */
export async function addSkillThatIsOff(stack: HarnessStack) {
  await stack.invoke('harness::chat-settings::set', {
    patch: { tools: { skills: { 'pull-review': false } } },
  })
  await stack.invoke('directory::skills::create', {
    id: REVIEW,
    content:
      '---\nname: pull-review\ndescription: Reviews a pull request\n---\nRead the whole diff first.\n',
  })
}

/** Its full name brings it for one message, or for good. */
export async function pickTheSkillThatIsOff(
  menu: Locator,
  stack: HarnessStack,
  picture: (name: string) => Promise<unknown>,
) {
  const page = menu.page()
  const both = menu.getByRole('option').filter({ hasText: REVIEW })
  await page.keyboard.type('/pull-revie')
  await expect(both).toHaveCount(0)
  await page.keyboard.type('w')
  await expect(both).toHaveCount(2)
  await expect(both.first()).toContainText('It is off in every project')
  await picture('off-in-the-menu')
  await both.first().click()
  await expect(menu).toHaveCount(0)
  await page.keyboard.type('please ')
  await picture('off-used-once')

  await page.keyboard.type('/pull-review')
  await both.last().click()
  await expect
    .poll(async () =>
      JSON.stringify(await stack.invoke('harness::chat-settings::get', {})),
    )
    .not.toContain('"pull-review":false')
  // On again, it is a skill like the others.
  await page.keyboard.type('/pull')
  await expect(both).toHaveCount(1)
  await expect(both).toContainText('Reviews a pull request')
  for (let i = 0; i < 5; i += 1) await page.keyboard.press('Backspace')
}
