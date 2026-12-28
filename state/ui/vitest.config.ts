import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: {
    // `tests/` holds Node's own tests.
    include: ['src/**/*.test.ts', 'src/**/*.test.tsx'],
    // Node's own localStorage is empty and hides jsdom's.
    execArgv: ['--no-experimental-webstorage'],
  },
})
