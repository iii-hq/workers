/**
 * As much as GitHub can give, on the app's own QuickJS: 300 things that wait,
 * a patch of 300 files, a description of 60 KB under 80 long comments. A step
 * past 250 ms ends the whole app, so the host fails the test by itself; with
 * MEASURE=1 each page says how long its longest step took.
 */

import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, type Json, WIDE, type World, world } from './fake'

const REPO = 'acme/shop'
const PULL = { repo: REPO, number: 482 }
const copy = (v: Json): Json => JSON.parse(JSON.stringify(v))
const from = <T>(n: number, make: (i: number) => T): T[] => Array.from({ length: n }, (_, i) => make(i))

/** Markdown as people and agents write it, `bytes` long, no two parts alike. */
function prose(bytes: number, seed = 0): string {
  const out: string[] = []
  for (let i = seed, size = 0; size < bytes; i++) {
    const part = [
      `## Part ${i}: what \`warehouse-${i}\` does`,
      `The stock check ${i} gave up after **${i} tries**, so a slow _api_ became an error page. See #${i}, @mira and https://example.com/a/${i}?b=${i}.`,
      `- [x] one thing ${i}\n- [ ] another <kbd>Ctrl</kbd>+<kbd>${i}</kbd>\n  - deeper ~~${i}~~`,
      `| Before ${i} | After |\n|---|---|\n| ${i} ms | <br>**${i * 2}** ms |`,
      `\`\`\`ts\nexport const wait${i} = (n: number) => sleep(${i} * n) // <details> stays\n\`\`\``,
      `<details><summary>Log ${i}</summary>\n\nline ${i} of the log <img width="390" height="844" alt="shot ${i}" src="https://github.com/user-attachments/assets/${String(i).padStart(8, '0')}-0a2d-4e1f-9b44-62b2a1d4e202">\n\n</details>`,
      `> [!NOTE]\n> Mind the ${i}th gap, it's <b>wide</b>. <!-- not for you ${i} -->`,
    ][i % 7]
    out.push(part)
    size += part.length + 2
  }
  return out.join('\n\n')
}

const card = (base: Json, i: number, repo: string): Json => ({
  ...copy(base),
  repo,
  number: 1000 + i,
  url: `https://github.com/${repo}/pull/${1000 + i}`,
  title: `Thing ${i} that has a title of a usual length, warehouse ${i * 7}`,
  excerpt: `${prose(380, i)}`.slice(0, 400),
  labels: from(6, (l) => ({
    name: `label ${(i + l) % 40}`,
    color: (((i + l) * 7919) % 0xffffff).toString(16).padStart(6, '0'),
  })),
})

/** The day of Acme, grown. */
function crowd(): World {
  const w = world()
  const day = w.day
  const pending = day['github::pending {}']
  const [some] = pending.repos.filter((r: Json) => r.items.length)
  const repos = from(20, (r) => `acme/place-${r}`)
  pending.repos = repos.map((repo, r) => ({
    repo,
    open_prs: 40,
    open_issues: 90,
    items: from(15, (i) => card(some.items[i % some.items.length], r * 15 + i, repo)),
  }))
  pending.order = pending.repos.flatMap((r: Json) => r.items.map((c: Json) => ({ repo: c.repo, number: c.number })))
  const over = day[`github::repo::overview {"repo":"${REPO}"}`]
  const [pr, issue] = [over.prs[0], over.issues[0]]
  over.prs = from(50, (i) => card(pr, i, REPO))
  over.issues = from(50, (i) => card(issue, 400 + i, REPO))
  over.prs_total = 300
  over.issues_total = 300
  for (const repo of repos) {
    const own = copy(over)
    for (const c of [...own.prs, ...own.issues]) c.repo = repo
    day[`github::repo::overview {"repo":"${repo}"}`] = { ...own, repo }
  }

  const item = day['github::item {"number":482,"repo":"acme/shop"}']
  item.body = prose(60_000)
  const said = item.talk.find((e: Json) => e.body)
  item.talk = from(80, (i) => ({ ...copy(said), id: 9000 + i, body: prose(20_000, i * 100) }))
  item.pull.checks = from(100, (i) => ({ ...copy(item.pull.checks[0]), name: `check ${i} (ubuntu, ${i})` }))

  const files = day['github::pr::files {"number":482,"patches":true,"repo":"acme/shop"}']
  const [file] = files.files
  const hunk = (i: number, lines: number) =>
    `@@ -${i},${lines} +${i},${lines} @@ run${i}()\n${from(lines, (n) => `${' +-'[n % 3]}  const value${n} = await ask(${i}, ${n}) // a line of code`).join('\n')}`
  files.files = from(300, (i) => ({
    ...copy(file),
    path: `inventory/src/part-${i % 30}/file-${i}.ts`,
    patch: hunk(i + 1, i ? 30 : 4000),
  }))
  files.total = 300
  files.threads = from(100, (i) => ({
    ...copy(files.threads[0]),
    path: files.files[i % 3].path,
    line: 3 * i + 3,
    comments: from(5, (c) => ({ ...copy(files.threads[0].comments[0]), id: i * 10 + c, body: prose(600, i + c) })),
  }))

  const made = day['github::pr::artifacts {"number":482,"repo":"acme/shop"}']
  const [first] = made.artifacts
  made.artifacts = from(100, (i) => ({ ...copy(first), number: i + 1, name: `Artifact ${i}` }))
  day['github::pr::artifact {"artifact":1,"number":482,"repo":"acme/shop"}'].body = prose(60_000)
  const log = day['github::run::failed-log {"repo":"acme/shop","run_id":482001}']
  log.steps[0].lines = from(2000, (i) => `${i} the banner was still there after ${i} s, and this is a line of a log`)
  return w
}

/** The longest step so far, and the test host's own deadline still in place. */
function timed(host: TestHost): () => number {
  let longest = 0
  const inner = host as unknown as { _budget(ms: number, where: string, go: () => unknown): unknown }
  const budget = inner._budget
  inner._budget = function (ms, where, go) {
    const start = performance.now()
    try {
      return budget.call(this, process.env.MEASURE ? 60_000 : ms, where, go)
    } finally {
      longest = Math.max(longest, performance.now() - start)
    }
  }
  return () => {
    const was = longest
    longest = 0
    return was
  }
}

let host: TestHost
afterEach(() => host.dispose())
async function look(
  name: string,
  page: string | null,
  params: Json,
  env: Json,
  steps: [string, () => Promise<unknown>][] = [],
) {
  host = await app(crowd(), env)
  const took = timed(host)
  const out: string[] = []
  if (page) await host.mount(page, params)
  else await host.mountWidget(name, params, { size: 'L', w: 358, h: 358 })
  await host.settle()
  out.push(`open ${took().toFixed(0)}`)
  for (const [what, go] of steps) {
    await go()
    await host.settle()
    out.push(`${what} ${took().toFixed(0)}`)
  }
  if (process.env.MEASURE) console.log(`MEASURE ${name}: ${out.join(', ')} ms`)
  expect([host.exceptions, host.violations, host.failed]).toEqual([[], [], null])
}
const press = (tag: string) => [tag, () => host.press(tag)] as [string, () => Promise<unknown>]

describe('a crowded GitHub', () => {
  it('the first page', () =>
    look('repos', 'root', {}, {}, [press('find'), ['type', () => host.type('query', 'warehouse 21')]]))
  it('the desk', () => look('desk', 'root', {}, WIDE, [['all open', () => host.select('which', 1)]]))
  it('one at a time', () => look('next', 'next', {}, {}))
  it('a repository', () =>
    look('repo', 'repo', { repo: REPO }, {}, [
      ['issues', () => host.select('kind', 1)],
      ['type', () => host.type('search', 'warehouse 21')],
    ]))
  it('a pull request', () =>
    look('pull', 'item', PULL, {}, [
      press('tab-talk'),
      press('earlier'),
      press('earlier'),
      press('tab-checks'),
      press('tab-files'),
      press('tab-artifacts'),
    ]))
  it('a pull request on a wide page', () => look('pull wide', 'item', PULL, WIDE))
  it('a file of 4,000 lines', () =>
    look('file', 'file', { ...PULL, path: 'inventory/src/part-0/file-0.ts' }, {}, [
      press('more-lines'),
      ['touch', () => host.select('lines-0', 2)],
      press('file-next'),
    ]))
  it('the files on a wide page', () =>
    look('files wide', 'file', { ...PULL, path: 'inventory/src/part-0/file-0.ts' }, WIDE))
  it('the last of 300 files, wide', () =>
    look('last file wide', 'file', { ...PULL, path: 'inventory/src/part-29/file-299.ts' }, WIDE))
  for (const id of ['waiting', 'stopped', 'next', 'repositories', 'built', 'release', 'agents'])
    it(`the widget ${id}`, () => look(id, null, {}, {}))
  it('an artifact', () => look('artifact', 'artifact', { ...PULL, artifact: 1 }, {}))
  it('the artifacts on a wide page', () => look('gallery', 'artifact', { ...PULL, artifact: 1 }, WIDE))
})
