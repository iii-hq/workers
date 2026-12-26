import { spawnSync } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterAll, expect, it } from 'vitest'

const dir = mkdtempSync(join(tmpdir(), 'growth-'))
afterAll(() => rmSync(dir, { recursive: true }))

const script = join(import.meta.dirname, 'check-suppression-growth.mjs')
const file = (name, content) => {
  const path = join(dir, name)
  writeFileSync(
    path,
    typeof content === 'string' ? content : JSON.stringify(content),
  )
  return path
}
const passes = (base, head, config) =>
  spawnSync(process.execPath, [
    script,
    file('base.json', base),
    file('head.json', head),
    ...(config ? [file('config.mjs', config)] : []),
  ]).status === 0
const rule = (count) => ({ 'a.tsx': { 'x/old': { count } } })
const CONFIG = "rules: { 'x/old': 'error' }"

it('lets counts shrink and stops them from growing', () => {
  expect(passes(rule(2), rule(1), CONFIG)).toBe(true)
  expect(passes(rule(1), rule(2), CONFIG)).toBe(false)
  expect(passes({ 'a.tsx': 1 }, { 'a.tsx': 2 })).toBe(false)
})

it('knows an old rule by the config, also when nothing of it is left', () => {
  expect(passes({}, rule(1), CONFIG)).toBe(false)
  expect(passes({}, { 'a.tsx': 1 })).toBe(false)
})

it('lets a rule in that the base does not have yet', () => {
  expect(passes(rule(1), rule(1), 'rules: {}')).toBe(true)
  const added = { 'a.tsx': { 'x/old': { count: 1 }, 'x/new': { count: 5 } } }
  expect(passes(rule(1), added, CONFIG)).toBe(true)
})
