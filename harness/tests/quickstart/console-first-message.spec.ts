import { mkdir, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { expect, type Locator, type Page, test } from '@playwright/test'

const ANTHROPIC_MODEL_ID = 'claude-sonnet-5-5'
const ANTHROPIC_MODEL_LABEL = /^sonnet[\s-]+5\.5(?:\s+default)?$/i
const OPENAI_MODEL_ID = 'gpt-5.6-luna'
const OPENAI_MODEL_LABEL = /^gpt[\s-]*5\.6[\s-]*luna(?:\s+default)?$/i

const ANTHROPIC_PROMPT = 'Reply with exactly QUICKSTART_ANTHROPIC_OK and nothing else.'
const ANTHROPIC_MARKER = 'QUICKSTART_ANTHROPIC_OK'
const OPENAI_SWITCH_PROMPT = 'Reply with exactly QUICKSTART_OPENAI_SWITCH_OK and nothing else.'
const OPENAI_SWITCH_MARKER = 'QUICKSTART_OPENAI_SWITCH_OK'
const OPENAI_NEW_CHAT_PROMPT = 'Reply with exactly QUICKSTART_OPENAI_NEW_CHAT_OK and nothing else.'
const OPENAI_NEW_CHAT_MARKER = 'QUICKSTART_OPENAI_NEW_CHAT_OK'

function required(name: string): string {
  const value = process.env[name]
  if (!value) throw new Error(`${name} is required`)
  return value
}

async function selectModel(page: Page, filter: string, modelLabel: RegExp, pickerLabel: RegExp) {
  const modelPicker = page.getByRole('button', { name: /^model(?::|\s|$)/i })
  await expect(modelPicker).toBeEnabled()
  await modelPicker.click()

  const modelMenu = page.getByRole('menu', { name: /^model:/i })
  await modelMenu.getByRole('combobox', { name: 'filter models' }).fill(filter)
  const model = modelMenu.getByRole('button', { name: modelLabel })
  await expect(model).toHaveCount(1)
  await model.click()
  await expect(modelPicker).toHaveAccessibleName(pickerLabel)
}

// A reply names its model only where it changes: `switchedTo` is the id its
// header carries then. Without one the reply has no header.
async function expectReplyModel(reply: Locator, switchedTo?: string) {
  if (switchedTo) {
    await expect(reply.locator(':scope > header .chat-agent-model')).toHaveAttribute('title', new RegExp(switchedTo))
  } else {
    await expect(reply.locator(':scope > header')).toHaveCount(0)
  }
}

async function sendExactMessage(page: Page, chat: Locator, prompt: string, marker: string, switchedTo?: string) {
  const composer = page.getByLabel('message composer')
  await composer.pressSequentially(prompt)
  await expect(composer).toHaveText(prompt)
  await page.getByRole('button', { name: 'send message' }).click()

  await expect(chat.locator('[data-message-role="user"]', { hasText: prompt })).toHaveCount(1)
  const assistant = chat.locator('[data-message-role="assistant"]', {
    hasText: marker,
  })
  await expect(assistant).toHaveCount(1)
  await expect(assistant.locator('.chat-prose')).toHaveText(marker)
  await expectReplyModel(assistant, switchedTo)
}

// The sidebar title is a heading the chat's model writes after the first ask,
// so the row is found by its session id, not by the prompt's opening words.
async function persistedChat(page: Page, sessionId: string) {
  await page.locator(`[data-conversation-id="${sessionId}"]`).first().click()
  const chat = page.locator(`[data-chat-session-id="${sessionId}"]`)
  await expect(chat).toHaveAttribute('data-chat-session-hydrated', 'true')
  return chat
}

test('switches from Sonnet 5.5 to Luna and starts a new Luna chat', async ({ page }) => {
  const consoleUrl = required('HARNESS_QUICKSTART_CONSOLE_URL')
  const artifactsRoot = required('HARNESS_QUICKSTART_ARTIFACTS_DIR')

  await page.goto(consoleUrl)

  const chatTab = page.getByRole('tab', { name: /^chat \+ traces/i })
  await chatTab.click()
  await expect(chatTab).toHaveAttribute('aria-selected', 'true')

  await selectModel(
    page,
    'Sonnet 5.5',
    ANTHROPIC_MODEL_LABEL,
    /^model:\s*claude[\s-]+sonnet[\s-]+5\.5\s+via\s+anthropic,\s*reasoning effort:/i,
  )

  const firstChat = page.locator('[data-chat-session-id]').first()
  const firstSessionId = await firstChat.getAttribute('data-chat-session-id')
  if (!firstSessionId) throw new Error('Console did not expose the persisted session id')
  await sendExactMessage(page, firstChat, ANTHROPIC_PROMPT, ANTHROPIC_MARKER)
  await expect(firstChat).toHaveAttribute('data-chat-session-hydrated', 'true')

  await selectModel(
    page,
    'GPT-5.6 Luna',
    OPENAI_MODEL_LABEL,
    /^model:\s*gpt[\s-]*5\.6[\s-]*luna\s+via\s+openai,\s*reasoning effort:/i,
  )
  await sendExactMessage(page, firstChat, OPENAI_SWITCH_PROMPT, OPENAI_SWITCH_MARKER, OPENAI_MODEL_ID)
  await expect(firstChat).toHaveAttribute('data-chat-session-id', firstSessionId)

  // The chat tab strip has its own "new chat" button; drive the sidebar's.
  await page
    .getByRole('navigation', { name: 'Chat actions' })
    .getByRole('button', { name: 'New chat', exact: true })
    .click()
  const secondChat = page.locator('[data-chat-session-id]').first()
  const secondSessionId = await secondChat.getAttribute('data-chat-session-id')
  if (!secondSessionId) throw new Error('Console did not expose the new persisted session id')
  expect(secondSessionId).not.toBe(firstSessionId)

  await selectModel(
    page,
    'GPT-5.6 Luna',
    OPENAI_MODEL_LABEL,
    /^model:\s*gpt[\s-]*5\.6[\s-]*luna\s+via\s+openai,\s*reasoning effort:/i,
  )
  await sendExactMessage(page, secondChat, OPENAI_NEW_CHAT_PROMPT, OPENAI_NEW_CHAT_MARKER)
  await expect(secondChat).toHaveAttribute('data-chat-session-hydrated', 'true')

  await page.reload()
  const reloadedFirst = await persistedChat(page, firstSessionId)
  await expect(
    reloadedFirst.locator('[data-message-role="user"]', {
      hasText: ANTHROPIC_PROMPT,
    }),
  ).toHaveCount(1)
  const reloadedAnthropic = reloadedFirst.locator('[data-message-role="assistant"]', { hasText: ANTHROPIC_MARKER })
  await expect(reloadedAnthropic).toHaveCount(1)
  // The composer names Luna by now, so this reply says that it is Sonnet's.
  await expectReplyModel(reloadedAnthropic, ANTHROPIC_MODEL_ID)
  await expect(
    reloadedFirst.locator('[data-message-role="user"]', {
      hasText: OPENAI_SWITCH_PROMPT,
    }),
  ).toHaveCount(1)
  const reloadedSwitch = reloadedFirst.locator('[data-message-role="assistant"]', { hasText: OPENAI_SWITCH_MARKER })
  await expect(reloadedSwitch).toHaveCount(1)
  await expectReplyModel(reloadedSwitch, OPENAI_MODEL_ID)

  const reloadedSecond = await persistedChat(page, secondSessionId)
  await expect(
    reloadedSecond.locator('[data-message-role="user"]', {
      hasText: OPENAI_NEW_CHAT_PROMPT,
    }),
  ).toHaveCount(1)
  const reloadedNewChat = reloadedSecond.locator('[data-message-role="assistant"]', { hasText: OPENAI_NEW_CHAT_MARKER })
  await expect(reloadedNewChat).toHaveCount(1)
  await expectReplyModel(reloadedNewChat)

  await mkdir(artifactsRoot, { recursive: true })
  await writeFile(
    path.join(artifactsRoot, 'browser-evidence.json'),
    `${JSON.stringify(
      {
        schema_version: 2,
        provider: 'openai',
        model: OPENAI_MODEL_ID,
        marker: OPENAI_NEW_CHAT_MARKER,
        providers: ['anthropic', 'openai'],
        models: [ANTHROPIC_MODEL_ID, OPENAI_MODEL_ID],
        scenarios: {
          model_switch_same_chat: true,
          openai_new_chat: true,
        },
        sessions: [
          {
            session_id: firstSessionId,
            turns: [
              {
                provider: 'anthropic',
                model: ANTHROPIC_MODEL_ID,
                marker: ANTHROPIC_MARKER,
              },
              {
                provider: 'openai',
                model: OPENAI_MODEL_ID,
                marker: OPENAI_SWITCH_MARKER,
              },
            ],
          },
          {
            session_id: secondSessionId,
            turns: [
              {
                provider: 'openai',
                model: OPENAI_MODEL_ID,
                marker: OPENAI_NEW_CHAT_MARKER,
              },
            ],
          },
        ],
        persisted_after_reload: true,
      },
      null,
      2,
    )}\n`,
  )
})
