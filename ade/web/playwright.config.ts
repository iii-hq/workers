import path from 'node:path'
import { defineConfig } from '@playwright/test'
import { genericConsoleTestIgnore } from './e2e/namespaced-provider-selection'
import { parallelWorkers } from './e2e/parallel-workers'

const artifactsRoot =
  process.env.CONSOLE_E2E_ARTIFACTS_DIR ??
  path.resolve(import.meta.dirname, '../../target/console-e2e')

export default defineConfig({
  testDir: './e2e',
  // The Workers, auto-compact and skills-and-servers fixtures start their own
  // Vite servers via test:e2e:workers, test:e2e:autocompact and
  // test:e2e:tool-switches.
  // The traces stress run has its own config and dev server
  // (`pnpm test:stress`, e2e/stress/playwright.config.ts).
  testIgnore: [
    ...genericConsoleTestIgnore(),
    '**/workers-settings.spec.ts',
    '**/autocompact-settings.spec.ts',
    '**/tool-switches.spec.ts',
    '**/stress/**',
  ],
  // Every test boots its own stack (engine, workers, ADE) on free ports, in
  // its own directory. That is a dozen processes and a browser: with two
  // tests on four cores the ones that open several chats time out. CI splits
  // the suite across machines (--shard) as well.
  fullyParallel: true,
  workers: parallelWorkers(4),
  retries: 0,
  timeout: 120_000,
  expect: { timeout: 15_000 },
  reporter: [['list']],
  outputDir: path.join(artifactsRoot, 'playwright-output'),
  use: {
    browserName: 'chromium',
    launchOptions: {
      ...(process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH
        ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH }
        : {}),
      ...(process.env.CONSOLE_E2E_BROWSER_CHANNEL
        ? { channel: process.env.CONSOLE_E2E_BROWSER_CHANNEL }
        : {}),
    },
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    video: 'retain-on-failure',
  },
})
