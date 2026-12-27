import { execFileSync } from 'node:child_process'
import { mkdir, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import path from 'node:path'
import type { Page } from '@playwright/test'
import { type ISdk, registerWorker } from 'iii-browser-sdk'
import { expect, type HarnessStack, test } from './harness-stack'

/*
 * One question to two models, against the isolated stack of UI-081: the engine,
 * the harness, the `ide` worker that makes the worktrees, the approval gate and
 * the console are real. Only the two models are scripted. What happens when one
 * of them is refused, or the mode can't be read, is in
 * lib/start-in-background.test.ts.
 */
test.use({
  scenario: 'console-several-models',
  viewport: { width: 1440, height: 900 },
})

const QUESTION = 'Which of you is better?'
const [FIRST, SECOND] = ['fixture-model', 'second-model']

interface Session {
  session_id: string
  metadata?: { model?: string; fs_scope?: { root?: string } }
}

const git = (cwd: string, ...args: string[]) =>
  execFileSync(
    'git',
    ['-c', 'user.name=Ada', '-c', 'user.email=ada@example.com', ...args],
    { cwd, encoding: 'utf8' },
  ).trim()

let folder = ''
let provider: ISdk | undefined
test.beforeEach(async () => {
  folder = await realpath(await mkdtemp(path.join(tmpdir(), 'several-models-')))
})
test.afterEach(async () => {
  await provider?.shutdown().catch(() => undefined)
  provider = undefined
  await rm(folder, { recursive: true, force: true })
})

/** The console lists a provider's models only while the provider is there; the
 *  scripted router has none. */
function serveProvider(stack: HarnessStack): void {
  const id = stack.ready.model.provider
  provider = registerWorker(stack.ready.engine_url, {
    workerName: `provider-${id}`,
  })
  provider.registerFunction(`provider::${id}::stream`, async () => null)
  provider.registerFunction('router::provider::list', async () => ({
    providers: [
      {
        id,
        name: id,
        display_name: 'Scripted',
        available: true,
        configured: true,
        credential_source: 'config',
        default_model: FIRST,
      },
    ],
  }))
}

/** What the model said in a chat; empty until it has. */
async function answerIn(
  stack: HarnessStack,
  session_id: string,
): Promise<string> {
  const { messages } = (await stack.invoke('session::messages', {
    session_id,
    roles: ['assistant'],
  })) as {
    messages: { message?: { content?: { type: string; text?: string }[] } }[]
  }
  return messages
    .flatMap(({ message }) => message?.content ?? [])
    .map(({ type, text }) => (type === 'text' ? (text ?? '') : ''))
    .join('')
}

const shown = (page: Page, selector: string) =>
  page.locator(selector).filter({ visible: true }).last()
/** The names on the picker's button: "Fixture Model, Second Model". */
const chosen = (page: Page) => shown(page, '[data-model-picker-name]')
const box = (page: Page) =>
  page.getByLabel('message composer').filter({ visible: true }).last()

async function newChatIn(page: Page, project: string): Promise<void> {
  const more = page.getByRole('button', {
    name: `more actions for project ${project}`,
  })
  await more.waitFor({ state: 'attached' })
  await more.focus()
  await page.keyboard.press('Enter')
  await page.getByRole('menuitem', { name: 'New conversation' }).click()
}

async function chooseBoth(page: Page): Promise<void> {
  const trigger = shown(page, '[data-model-picker-trigger]')
  const option = (id: string) =>
    shown(page, '[data-model-picker-content]').locator(
      `[data-model-option$="${id}"]`,
    )
  await trigger.click()
  await option(FIRST).first().click()
  // A plain click may close it, as it does for one model.
  if (!(await option(SECOND).first().isVisible())) await trigger.click()
  await option(SECOND)
    .first()
    .click({ modifiers: ['Shift'] })
  await page.keyboard.press('Escape')
  await expect(chosen(page)).toHaveText(/, /)
}

async function ask(page: Page): Promise<void> {
  await box(page).click()
  await box(page).fill(QUESTION)
  await page
    .getByRole('button', { name: 'send message' })
    .filter({ visible: true })
    .last()
    .click()
}

test('two models answer in two worktrees of one commit, in the mode of the chat', async ({
  page,
  stack,
}) => {
  const shop = path.join(folder, 'shop')
  await mkdir(shop)
  git(shop, 'init', '-q', '-b', 'main')
  await writeFile(path.join(shop, 'app.txt'), 'one\n')
  git(shop, 'add', '.')
  git(shop, 'commit', '-q', '-m', 'Begin')
  serveProvider(stack)
  await stack.invoke('harness::projects::create', {
    name: 'Shop',
    color: 'blue',
    folders: [shop],
  })
  const own = stack.ready.session.id
  const chats = async () => {
    const { sessions } = (await stack.invoke('session::list', {
      limit: 50,
    })) as { sessions: Session[] }
    return sessions.filter(({ session_id }) => session_id !== own)
  }

  await page.goto(stack.consoleUrl)
  await newChatIn(page, 'Shop')
  await chooseBoth(page)
  // The mode for new chats is Full in this stack.
  await page
    .getByRole('combobox', { name: 'approval mode' })
    .filter({ visible: true })
    .last()
    .click()
  await page.getByRole('option', { name: /^Manual/ }).click()
  await ask(page)

  // The box is free for the next question, which goes to one model again.
  await expect(box(page)).toHaveText('')
  await expect(chosen(page)).not.toHaveText(/, /)
  // The scripted router gives each answer to its own model only, so this is
  // also the proof of who was asked.
  await expect
    .poll(
      async () =>
        Object.fromEntries(
          await Promise.all(
            (await chats()).map(async ({ session_id, metadata }) => [
              metadata?.model?.split('::').pop(),
              await answerIn(stack, session_id),
            ]),
          ),
        ),
      { timeout: 40_000 },
    )
    .toEqual({ [FIRST]: 'The first is.', [SECOND]: 'The second is.' })

  const asked = await chats()
  expect(asked).toHaveLength(2)
  const made = git(shop, 'worktree', 'list', '--porcelain')
    .split('\n')
    .filter((line) => line.startsWith('worktree '))
    .map((line) => line.slice('worktree '.length))
    .filter((at) => at !== shop)
  expect(made).toHaveLength(2)
  expect(asked.map((c) => c.metadata?.fs_scope?.root).sort()).toEqual(
    made.sort(),
  )
  const begin = git(shop, 'rev-parse', 'HEAD')
  for (const at of made) expect(git(at, 'rev-parse', 'HEAD')).toBe(begin)
  for (const { session_id } of asked)
    expect(
      await stack.invoke('approval::get-settings', { session_id }),
    ).toMatchObject({ settings: { mode: 'manual' }, source: 'stored' })
})

test('none starts in a folder without git, and everything is back in the box', async ({
  page,
  stack,
}) => {
  const plain = path.join(folder, 'plain')
  await mkdir(plain)
  serveProvider(stack)
  await stack.invoke('harness::projects::create', {
    name: 'Plain',
    color: 'blue',
    folders: [plain],
  })
  const count = async () => {
    const { sessions } = (await stack.invoke('session::list', {
      limit: 50,
    })) as { sessions: Session[] }
    return sessions.length
  }

  await page.goto(stack.consoleUrl)
  await newChatIn(page, 'Plain')
  await chooseBoth(page)
  const before = await count()
  await ask(page)
  await expect(
    page.locator('[data-background-notice]').filter({ hasText: 'Not sent' }),
  ).toContainText('no git repository')
  await expect(box(page)).toContainText(QUESTION)
  await expect(chosen(page)).toHaveText(/, /)
  expect(await count()).toBe(before)
})
