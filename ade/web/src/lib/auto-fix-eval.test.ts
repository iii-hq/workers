import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { expect, it } from 'vitest'
import { autoFixMessage, autoFixNews } from './auto-fix'
import { fixChecksTask } from './pull-request-task'

/** The eval of these messages with real models: `ade/evals/auto-fix`. */
const file = (name: string) =>
  path.resolve(import.meta.dirname, '../../../evals/auto-fix', name)
const read = (name: string) => JSON.parse(readFileSync(file(name), 'utf8'))
interface Case {
  id: string
  failing: string[]
  reviews?: number
  log?: string[]
  /** The task a button writes; Auto-fix's own message without it. */
  button?: 'fix'
}

const url = 'https://github.com/o/r/pull/9'
const pr = {
  repo: 'o/r',
  number: 9,
  title: 'Add up the till',
  url,
  headRefName: 'fix/till',
  merge: { mergeable: '', status: '', review: '', base: 'main', head: '' },
}
const seen = { url, failing: [], reviews: 0, conflict: false, reports: 0 }

function messageOf({ failing, reviews = 0, log = [], button }: Case): string {
  if (button === 'fix')
    return fixChecksTask(
      pr,
      failing.map((name) => ({ name, log: { lines: log, cut: false } })),
    )
  const now = { open: true, failing, reviews, conflict: false }
  return autoFixMessage(url, autoFixNews(seen, now))
}

it('are asked of a model as the console writes them', () => {
  const cases: Case[] = read('cases.json')
  const prompts = Object.fromEntries(
    cases.map((one) => [one.id, messageOf(one)]),
  )
  // After a change of a message: put this into ade/evals/auto-fix/prompts.json.
  expect(read('prompts.json')).toEqual(prompts)
})

it('has cases and a grading that hold, which needs no model', () => {
  const said = execFileSync('python3', [file('run.py'), '--self-test'], {
    encoding: 'utf8',
  })
  expect(said).toContain('self-test ok')
})

/** A stand-in for the CLI: `compose` stays up, and only then a model is listed. */
const III = `#!/usr/bin/env bash
up="$(dirname -- "$0")/up"
case "$1" in
  compose) touch "$up"; exec sleep 30 ;;
  call) [[ -e "$up" ]] && echo '{"id":"made-up"}' ;;
esac
`

it('starts its engine with a CLI named from the folder one is in', () => {
  const folder = mkdtempSync(path.join(tmpdir(), 'auto-fix-eval-'))
  try {
    writeFileSync(path.join(folder, 'iii'), III, { mode: 0o755 })
    const said = execFileSync('bash', [file('run.sh'), '--self-test'], {
      cwd: folder,
      encoding: 'utf8',
      env: {
        PATH: process.env.PATH,
        III_BIN: './iii',
        ANTHROPIC_API_KEY: 'made-up',
        AUTO_FIX_MODEL: 'anthropic::made-up',
      },
    })
    expect(said).toContain('self-test ok')
  } finally {
    rmSync(folder, { recursive: true })
  }
}, 20_000)
