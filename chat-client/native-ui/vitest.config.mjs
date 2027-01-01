import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: {
    include: ['test/**/*.test.ts'],
    // The bundle is built once (esbuild + babel), then the page tests run it in QuickJS.
    globalSetup: ['test/global-setup.ts'],
    // The app never reads the machine's zone: a wrong one here shows where it would.
    env: {
      TZ: 'Pacific/Apia',
      // The deadline of a step is wall time: on a machine that does much else it says nothing of the script. As in CI.
      III_NATIVE_UI_BUDGET_SCALE: process.env.III_NATIVE_UI_BUDGET_SCALE ?? '4',
    },
    testTimeout: 30_000,
    hookTimeout: 120_000,
  },
})
