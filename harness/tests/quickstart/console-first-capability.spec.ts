import { mkdir, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { expect, type Locator, type Page, test } from '@playwright/test'

const MODEL_ID = 'claude-sonnet-5-5'
const MODEL_LABEL = /^sonnet[\s-]+5\.5(?:\s+default)?$/i
const CAPABILITY_FUNCTION = 'shell::exec'
const CAPABILITY_OUTPUT_MARKER = 'HARNESS_FIRST_CAPABILITY_OUTPUT'
const RESPONSE_MARKER = 'HARNESS_FIRST_CAPABILITY_OK'
const PROMPT =
  `Use ${CAPABILITY_FUNCTION} exactly once to run printf with arguments ` +
  `["%s", "${CAPABILITY_OUTPUT_MARKER}"]. After the function succeeds, ` +
  `reply with exactly ${RESPONSE_MARKER} and nothing else.`

function required(name: string): string {
  const value = process.env[name]
  if (!value) throw new Error(`${name} is required`)
  return value
}

async function selectSonnet(page: Page) {
  const modelPicker = page.getByRole('button', { name: /^model(?::|\s|$)/i })
  await expect(modelPicker).toBeEnabled()
  await modelPicker.click()

  const modelMenu = page.getByRole('menu', { name: /^model:/i })
  await modelMenu.getByRole('combobox', { name: 'filter models' }).fill('Sonnet 5.5')
  const sonnet = modelMenu.getByRole('button', { name: MODEL_LABEL })
  await expect(sonnet).toHaveCount(1)
  await sonnet.click()
  await expect(modelPicker).toHaveAccessibleName(
    /^model:\s*claude[\s-]+sonnet[\s-]+5\.5\s+via\s+anthropic,\s*reasoning effort:/i,
  )
}

// The Console names the model once per turn, in the header of the turn's
// first reply; the reply after the function call continues under it.
async function expectTurnModel(userMessage: Locator) {
  const firstReply = userMessage.locator('xpath=following::article[@data-message-role="assistant"][1]')
  await expect(firstReply).not.toHaveAttribute('data-continuation')
  await expect(firstReply.locator(':scope > header')).toContainText(MODEL_ID)
}

test('completes and reloads the first real Harness capability', async ({ page }) => {
  const consoleUrl = required('HARNESS_QUICKSTART_CONSOLE_URL')
  const artifactsRoot = required('HARNESS_QUICKSTART_ARTIFACTS_DIR')

  await page.goto(consoleUrl)

  const chatTab = page.getByRole('tab', { name: /^chat \+ traces/i })
  await chatTab.click()
  await expect(chatTab).toHaveAttribute('aria-selected', 'true')

  await selectSonnet(page)

  const composer = page.getByLabel('message composer')
  await composer.pressSequentially(PROMPT)
  await expect(composer).toHaveText(PROMPT)
  await page.getByRole('button', { name: 'send message' }).click()

  const userMessage = page.locator('[data-message-role="user"]', { hasText: PROMPT })
  await expect(userMessage).toHaveCount(1)
  const chat = userMessage.locator('xpath=ancestor::section[@data-chat-session-id][1]')
  const sessionId = await chat.getAttribute('data-chat-session-id')
  if (!sessionId) throw new Error('Console did not expose the capability session id')
  const functionCard = chat.locator(`[data-function-id="${CAPABILITY_FUNCTION}"]`)
  await expect(functionCard).toHaveCount(1, { timeout: 90_000 })
  await expect(functionCard).toHaveAttribute('data-function-status', 'done', { timeout: 90_000 })

  const assistant = chat.locator('[data-message-role="assistant"]', {
    hasText: RESPONSE_MARKER,
  })
  await expect(assistant).toHaveCount(1, { timeout: 90_000 })
  await expect(assistant.locator(':scope > div')).toHaveText(RESPONSE_MARKER)
  await expectTurnModel(userMessage)
  await expect(chat).toHaveAttribute('data-chat-session-hydrated', 'true')

  await page.reload()
  // The sidebar title is a title the writing worker writes, not the prompt.
  await page.locator(`[data-conversation-id="${sessionId}"]`).first().click()
  const reloaded = page.locator(`[data-chat-session-id="${sessionId}"]`)
  await expect(reloaded).toHaveAttribute('data-chat-session-hydrated', 'true')
  const reloadedUserMessage = reloaded.locator('[data-message-role="user"]', { hasText: PROMPT })
  await expect(reloadedUserMessage).toHaveCount(1)
  const reloadedFunctionCard = reloaded.locator(`[data-function-id="${CAPABILITY_FUNCTION}"]`)
  await expect(reloadedFunctionCard).toHaveCount(1)
  await expect(reloadedFunctionCard).toHaveAttribute('data-function-status', 'done')
  await reloadedFunctionCard.locator('button[aria-expanded]').first().click()
  await expect(reloadedFunctionCard.locator('[data-function-pane="response"] code, .shui-pre.out code')).toContainText(
    CAPABILITY_OUTPUT_MARKER,
  )
  const reloadedAssistant = reloaded.locator('[data-message-role="assistant"]', { hasText: RESPONSE_MARKER })
  await expect(reloadedAssistant).toHaveCount(1)
  await expect(reloadedAssistant.locator(':scope > div')).toHaveText(RESPONSE_MARKER)
  await expectTurnModel(reloadedUserMessage)

  await mkdir(artifactsRoot, { recursive: true })
  await writeFile(
    path.join(artifactsRoot, 'first-capability-browser-evidence.json'),
    `${JSON.stringify(
      {
        schema_version: 1,
        provider: 'anthropic',
        model: MODEL_ID,
        session_id: sessionId,
        prompt: PROMPT,
        response_marker: RESPONSE_MARKER,
        capability_function: CAPABILITY_FUNCTION,
        capability_output_marker: CAPABILITY_OUTPUT_MARKER,
        function_rendered: true,
        output_rendered_after_reload: true,
        persisted_after_reload: true,
      },
      null,
      2,
    )}\n`,
  )
})
