import { type ChildProcess, spawn } from 'node:child_process'
import { mkdir, mkdtemp, readFile, rm, watch } from 'node:fs/promises'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import type { Page } from '@playwright/test'
import { test as base, expect } from '@playwright/test'
import { type ISdk, registerWorker } from 'iii-browser-sdk'

interface ReadyManifest {
  schema_version: '1'
  run_id: string
  scenario_id: string
  scenario_slug: string
  driver: 'direct' | 'playground'
  run_root: string
  result_path: string
  engine_url: string
  console_url: string
  session: { id: string; title: string }
  model: { id: string; provider: string }
  message: string
  functions: Record<string, string>
  send: Record<string, unknown>
}

export interface RunEvidence {
  run_id: string
  session_id: string
  turn_id: string | null
  send_response: unknown
  status: unknown
  transcript: unknown[]
  generations_consumed: number
  generations_total: number
  trace_summary: {
    trace_count: number
    span_count: number
    error_count: number
    pending_span_count: number
    turn_ids: string[]
  }
}

export interface PlaygroundResult {
  schema_version: '1'
  scenario_id: string
  classification:
    | 'pass'
    | 'setup_error'
    | 'contract_failure'
    | 'timeout'
    | 'process_crash'
    | 'runner_error'
  failure: string | null
  evidence: RunEvidence | null
  artifacts: string[]
}

interface TurnCompletedEvent {
  session_id: string
  turn_id: string
  status: 'completed' | 'cancelled' | 'failed'
  timestamp: number
}

export interface HarnessStack {
  ready: ReadyManifest
  consoleUrl: string
  /** Send the scenario's message with `harness::send`. */
  send(): Promise<unknown>
  /** Call any engine function, the way an agent or another worker would. */
  invoke(functionId: string, payload: Record<string, unknown>): Promise<unknown>
  waitForTurnCompleted(): Promise<TurnCompletedEvent>
  finish(): Promise<PlaygroundResult>
}

interface FixtureValues {
  scenario: string
  stack: HarnessStack
}

function required(name: string): string {
  const value = process.env[name]
  if (!value) throw new Error(`${name} is required for Console E2E`)
  return value
}

function workerArgs(): string[] {
  return [
    ['queue', 'QUEUE_BIN'],
    ['iii-directory', 'III_DIRECTORY_BIN'],
    ['session-manager', 'SESSION_MANAGER_BIN'],
    ['context-manager', 'CONTEXT_MANAGER_BIN'],
    ['cron', 'CRON_BIN'],
    ['state', 'STATE_BIN'],
    ['database', 'DATABASE_BIN'],
  ].flatMap(([name, env]) => ['--worker-bin', `${name}=${required(env)}`])
}

function childExit(
  child: ChildProcess,
): Promise<{ code: number | null; signal: NodeJS.Signals | null }> {
  return new Promise((resolve) => {
    child.once('exit', (code, signal) => resolve({ code, signal }))
  })
}

async function waitForReady(
  readyFile: string,
  exit: Promise<{ code: number | null; signal: NodeJS.Signals | null }>,
): Promise<ReadyManifest> {
  const read = async (): Promise<ReadyManifest | null> => {
    try {
      return JSON.parse(await readFile(readyFile, 'utf8')) as ReadyManifest
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code
      if (code === 'ENOENT' || error instanceof SyntaxError) return null
      throw error
    }
  }
  const existing = await read()
  if (existing) return existing

  const changes = watch(path.dirname(readyFile))
  const timeout = delay(70_000).then(() => {
    throw new Error(`timed out waiting for ${readyFile}`)
  })
  const exited = exit.then(({ code, signal }) => {
    throw new Error(
      `harness-integration exited before ready (code=${String(code)}, signal=${String(signal)})`,
    )
  })
  const appeared = (async () => {
    for await (const event of changes) {
      if (event.filename && event.filename !== path.basename(readyFile))
        continue
      const manifest = await read()
      if (manifest) return manifest
    }
    throw new Error(`ready-file watcher closed before ${readyFile} appeared`)
  })()
  try {
    return await Promise.race([appeared, exited, timeout])
  } finally {
    await changes.return?.()
  }
}

function armCompletion(
  sdk: ISdk,
  ready: ReadyManifest,
): Promise<TurnCompletedEvent> {
  const functionId = `console-e2e::turn-completed::${ready.run_id}`
  let functionRef: ReturnType<ISdk['registerFunction']> | undefined
  let observerRef: ReturnType<ISdk['observe']> | undefined
  let timer: NodeJS.Timeout | undefined
  const cleanup = () => {
    if (timer) clearTimeout(timer)
    try {
      void observerRef?.dispose()
      functionRef?.unregister()
    } catch {
      // The isolated stack may already be shutting down.
    }
  }
  return new Promise<TurnCompletedEvent>((resolve, reject) => {
    functionRef = sdk.registerFunction(
      functionId,
      async (payload) => {
        const event = (payload as { output?: TurnCompletedEvent } | null)
          ?.output
        if (!event || event.session_id !== ready.session.id) return null
        cleanup()
        resolve(event)
        return null
      },
      { metadata: { internal: true } },
    )
    observerRef = sdk.observe(
      {
        function_id: 'harness::on-turn-completed',
        filters: { 'input.session_id': { $eq: ready.session.id } },
        capture: ['output'],
      },
      functionId,
    )
    timer = setTimeout(() => {
      cleanup()
      reject(new Error('harness::on-turn-completed was not delivered'))
    }, 60_000)
  })
}

export const test = base.extend<FixtureValues>({
  scenario: ['', { option: true }],
  stack: async ({ scenario }, use, testInfo) => {
    if (!scenario) throw new Error('test.use({ scenario }) is required')
    const artifactsRoot = path.resolve(
      process.env.CONSOLE_E2E_ARTIFACTS_DIR ??
        path.join(testInfo.project.outputDir, '..'),
    )
    await mkdir(artifactsRoot, { recursive: true })
    const controlDir = await mkdtemp(path.join(artifactsRoot, 'runner-'))
    const readyFile = path.join(controlDir, 'ready.json')
    const args = [
      'playground',
      '--scenario',
      scenario,
      '--engine-bin',
      required('III_BIN'),
      '--harness-bin',
      required('HARNESS_BIN'),
      '--console-bin',
      required('CONSOLE_BIN'),
      '--artifacts-dir',
      artifactsRoot,
      '--ready-file',
      readyFile,
      ...workerArgs(),
    ]
    const child = spawn(required('HARNESS_INTEGRATION_BIN'), args, {
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    const exit = childExit(child)
    const stdout: Buffer[] = []
    const stderr: Buffer[] = []
    child.stdout.on('data', (chunk: Buffer) => stdout.push(chunk))
    child.stderr.on('data', (chunk: Buffer) => stderr.push(chunk))

    let sdk: ISdk | undefined
    let ready: ReadyManifest | undefined
    let finalized: Promise<PlaygroundResult> | undefined
    const attachLogs = async () => {
      await testInfo.attach('harness-integration.stdout', {
        body: Buffer.concat(stdout),
        contentType: 'text/plain',
      })
      await testInfo.attach('harness-integration.stderr', {
        body: Buffer.concat(stderr),
        contentType: 'text/plain',
      })
    }
    const finish = (): Promise<PlaygroundResult> => {
      if (finalized) return finalized
      finalized = (async () => {
        if (!ready)
          throw new Error('playground did not publish a ready manifest')
        if (sdk) await sdk.shutdown().catch(() => undefined)
        if (child.exitCode === null && child.signalCode === null) {
          child.kill('SIGTERM')
        }
        // Let the runner finish its 30s evidence collection and 15s teardown.
        const exited = await Promise.race([
          exit,
          delay(60_000).then(() => null),
        ])
        if (!exited) {
          child.kill('SIGKILL')
          await exit
        }
        await attachLogs()
        if (!exited)
          throw new Error(
            'harness-integration did not finish shutdown within 60s',
          )
        const result = JSON.parse(
          await readFile(ready.result_path, 'utf8'),
        ) as PlaygroundResult
        await testInfo.attach('playground-result', {
          body: JSON.stringify(result, null, 2),
          contentType: 'application/json',
        })
        return result
      })()
      return finalized
    }

    try {
      ready = await waitForReady(readyFile, exit)
      const manifest = ready
      const connectedSdk = registerWorker(manifest.engine_url)
      sdk = connectedSdk
      const stack: HarnessStack = {
        ready: manifest,
        consoleUrl: manifest.console_url,
        send: () =>
          connectedSdk.call({
            function_id: 'harness::send',
            payload: manifest.send,
          }),
        invoke: (functionId, payload) =>
          connectedSdk.call({ function_id: functionId, payload }),
        waitForTurnCompleted: () => armCompletion(connectedSdk, manifest),
        finish,
      }
      await use(stack)
    } catch (error) {
      if (child.exitCode === null && child.signalCode === null) {
        child.kill('SIGTERM')
      }
      await exit.catch(() => undefined)
      await attachLogs()
      throw error
    } finally {
      if (!finalized && ready) await finish().catch(() => undefined)
      await rm(controlDir, { recursive: true, force: true })
    }
  },
})

export { expect }

/** Open and hydrate a session by its label, avoiding nested row action buttons. */
export async function openSession(
  page: Page,
  stack: HarnessStack,
): Promise<void> {
  await page.goto(stack.consoleUrl)
  // Let the Console settle its initial local-draft selection before changing
  // sessions; otherwise that bootstrap effect can overwrite this click. The
  // draft has no sidebar row, but its chat view mounts once it is selected.
  await expect(page.locator('[data-chat-session-id]')).toHaveCount(1)
  const session = page.getByRole('button', {
    name: `open ${stack.ready.session.title}`,
    exact: true,
  })
  // The title's box runs under the row's actions, and a click there lands on them
  // with no error, because they sit inside the same button. Its start is on show.
  await session
    .getByText(stack.ready.session.title, { exact: true })
    .click({ position: { x: 4, y: 4 } })
  await expect(session).toHaveAttribute('aria-current', 'page')
  await expect(
    page.locator(`[data-chat-session-id="${stack.ready.session.id}"]`),
  ).toHaveAttribute('data-chat-session-hydrated', 'true')
}

export function expectPassingResult(result: PlaygroundResult): void {
  expect(result.classification).toBe('pass')
}

/** Start a side chat the way a person does: New, in the context pane. */
export async function newSideChat(page: Page): Promise<void> {
  const pane = page.locator('[data-context-pane-button]')
  if ((await pane.getAttribute('aria-label')) !== 'Hide context pane') {
    await pane.click()
  }
  await page.locator('[data-side-chat-new]').click()
}
