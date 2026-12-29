import { defineConfig } from '@playwright/test'
import stress from './playwright.config'

/**
 * The cold start run: `pnpm test:cold-start`. The stress run's settings
 * without its dev server: these open the built console, served by `ade`.
 */
export default defineConfig({
  ...stress,
  testMatch: [
    'cold-start.spec.ts',
    'saved-chat-list.spec.ts',
    'chat-traffic.spec.ts',
  ],
  webServer: undefined,
})
