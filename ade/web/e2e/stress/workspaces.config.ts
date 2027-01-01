import { defineConfig } from '@playwright/test'
import base from './playwright.config'

/**
 * Workspace switching: `pnpm test:workspaces`. Apart from the other stress
 * runs because CI runs this one: what fails it are counts, which a busy
 * machine doesn't change, so its tests may also run side by side.
 */
export default defineConfig({
  ...base,
  testMatch: ['workspaces.spec.ts'],
  fullyParallel: true,
  workers: 2,
  timeout: 120_000,
  expect: { timeout: 10_000 },
  use: { ...base.use, actionTimeout: 15_000 },
})
