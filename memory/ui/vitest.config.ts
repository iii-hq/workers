import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: {
    include: ['tests/**/*.test.ts', 'tests/**/*.test.tsx'],
    // Node's own localStorage is empty and hides jsdom's.
    execArgv: ['--no-experimental-webstorage'],
  },
})
