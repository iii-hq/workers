import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'

it('builds the session manager before the documented cold start run', () => {
  const readme = readFileSync(
    new URL('./e2e/stress/README.md', import.meta.url),
    'utf8',
  )
  const setup = readme
    .split('## Cold start')[1]
    .split('pnpm test:cold-start')[0]
  expect(setup).toContain(
    'cargo build --locked --manifest-path ../../session-manager/Cargo.toml',
  )
  expect(setup).toContain(
    'COLD_START_SESSION_MANAGER_BIN=../../session-manager/target/debug/session-manager',
  )
})
