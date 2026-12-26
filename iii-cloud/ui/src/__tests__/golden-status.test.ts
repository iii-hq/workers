import { describe, expect, it } from 'vitest'
import golden from '../../../tests/golden/schemas/iii-cloud.status.json'
import type { Status } from '../types'

/** Every key of `Status`: the compiler fails here when `types.ts` gains or loses one, the test when the worker's schema does. */
const STATUS_KEYS: Record<keyof Status, true> = {
  worker: true,
  connection: true,
  project: true,
  check: true,
  check_stale: true,
  check_values_changed: true,
  checks: true,
  check_baseline: true,
  problems: true,
  secrets: true,
  variables: true,
  pr: true,
  pr_error: true,
  deploys: true,
  refreshed_at: true,
  reset: true,
  agent: true,
  handoff_brief: true,
  auto_fix: true,
  compose_files: true,
  candidate_compose_files: true,
  recent_projects: true,
  linked_projects: true,
  candidate: true,
  skipped_values: true,
  work_file: true,
  sending: true,
  running_deploys: true,
  sending_deploys: true,
  fix_deploys: true,
  agents: true,
  production: true,
  project_missing: true,
  refresh_error: true,
  override_choices: true,
  skipped_problems: true,
  can: true,
}

describe('Status against the worker schema', () => {
  it('has the top-level properties the worker sends, and no others', () => {
    expect(Object.keys(golden.response_schema.properties).sort()).toEqual(Object.keys(STATUS_KEYS).sort())
  })
})
