#!/usr/bin/env node
/**
 * A baseline of known findings only shrinks. ESLint accepts whatever counts
 * `eslint-suppressions.json` holds, so a change that adds a violation and
 * bumps its count would pass `lint:design`; this compares every count with
 * the base revision's file and fails on any growth (a new file or rule in
 * the baseline counts as growth from zero).
 *
 *   node scripts/check-suppression-growth.mjs <base.json> <head.json> [<base config>]
 *
 * With the base's `eslint.config.mjs`, a rule that file doesn't name is new:
 * it starts with the findings there are that day. An old rule whose findings
 * are all gone is still named there, so its count stays at zero.
 *
 * `react-compiler-skips.json` goes through the same check; it holds one
 * number per file.
 *
 * No base file (the gate's first baseline) passes.
 */
import { existsSync, readFileSync } from 'node:fs'
import { basename } from 'node:path'

const [basePath, headPath, configPath] = process.argv.slice(2)
if (!basePath || !headPath) {
  console.error(
    'usage: check-suppression-growth.mjs <base.json> <head.json> [<base config>]',
  )
  process.exit(2)
}
if (!existsSync(basePath)) {
  console.log(
    'No suppression baseline at the base revision: nothing to compare.',
  )
  process.exit(0)
}

const read = (path) =>
  Object.fromEntries(
    Object.entries(JSON.parse(readFileSync(path, 'utf8'))).map(
      ([file, rules]) => [
        file,
        typeof rules === 'number'
          ? { 'react-compiler': { count: rules } }
          : rules,
      ],
    ),
  )
const base = read(basePath)
const head = read(headPath)

const config = existsSync(configPath ?? '') && readFileSync(configPath, 'utf8')
const isNew = (rule) => config !== false && !config.includes(`'${rule}'`)
const grown = []
for (const [file, rules] of Object.entries(head)) {
  for (const [rule, { count }] of Object.entries(rules)) {
    if (isNew(rule)) continue
    const before = base[file]?.[rule]?.count ?? 0
    if (count > before) grown.push(`${file}  ${rule}: ${before} → ${count}`)
  }
}

if (grown.length > 0) {
  console.error(
    [
      `${basename(headPath)} grew. Fix the new findings instead of counting them:`,
      ...grown.map((line) => `  ${line}`),
      'See ade/web/AGENTS.md.',
    ].join('\n'),
  )
  process.exit(1)
}
console.log('Suppression counts did not grow.')
