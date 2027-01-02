/**
 * The page check's rules about controls (`packages/console-ui`), which mind
 * only what a change adds.
 */
import { execFileSync, spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { lintWorkerUi } from '@iii-dev/console-ui/lint-worker-ui'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { added } from '../../../../packages/console-ui/lint-new.mjs'

const IMPORTS = `import { Button as Press, DropdownMenuItem, IconButton, Input, Select, ShadcnTextarea, Switch } from '@iii-dev/console-ui'
import { ChevronUp, Trash as Bin } from '@iii-workers/icons'
`
let root: string

beforeEach(() => {
  root = join(mkdtempSync(join(tmpdir(), 'page-check-')), 'shop', 'ui')
  mkdirSync(root, { recursive: true })
})
afterEach(() => rmSync(join(root, '../..'), { recursive: true }))

function lint(markup: string, imports = IMPORTS) {
  writeFileSync(
    join(root, 'page.tsx'),
    `${imports}export const Page = () => (<>${markup}</>)\n`,
  )
  return lintWorkerUi({ root, strict: true })
}
const rulesOf = (markup: string, imports?: string) =>
  lint(markup, imports).noted.map((finding) => finding.rule)

describe('a control without a name', () => {
  it.each([
    '<Press><ChevronUp /></Press>',
    '<Press onClick={() => { run("Save") }}><Bin aria-hidden /></Press>',
    '<Press>{open ? <ChevronUp /> : <Bin />}</Press>',
    '<Press />',
    '<Press aria-label=""><Bin /></Press>',
    '<Press><Icons.Trash /></Press>',
    '<Select<Array<Kind>> value={kind} options={kinds} />',
    '<Input value={name} placeholder="Name" onChange={rename} />',
    '<Switch checked={on} />',
    '<Select<Kind> value={kind} options={kinds} />',
    // `SettingsField` names what takes the props it hands over, only that.
    '<SettingsField label="Guidance" renderControl={(props) => <ShadcnTextarea rows={4} />} />',
  ])('is found: %s', (markup) => {
    expect(rulesOf(markup)).toEqual(['control-name'])
  })

  it.each([
    '<Press>Save</Press>',
    '<Press>{label}</Press>',
    '<Press>{icon ? <ChevronUp /> : label}</Press>',
    '<Press>{label ?? <ChevronUp />}</Press>',
    // biome-ignore lint/suspicious/noTemplateCurlyInString: a page's source
    '<Press>{busy ? "Saving" : `Save ${count}`}</Press>',
    '<Press><Bin /> Clear</Press>',
    '<Press>{open ? <><Bin /> Clear</> : null}</Press>',
    '<Press><Summary row={row} /></Press>',
    '<Press asChild><a href="/x" aria-label="Docs"><ChevronUp /></a></Press>',
    '<Press><img alt="Mark" src={mark} /></Press>',
    '<Press aria-label="Close"><ChevronUp /></Press>',
    '<Press aria-hidden tabIndex={-1}><ChevronUp /></Press>',
    '<Press {...props}><ChevronUp /></Press>',
    '<IconButton label="Close"><ChevronUp /></IconButton>',
    '<PopoverTrigger render={<Press variant="ghost" />}>Add</PopoverTrigger>',
    '<label>Name <Input value={name} onChange={rename} /></label>',
    '<Label>Name <Input value={name} onChange={rename} /></Label>',
    '<Input id="name" value={name} onChange={rename} />',
    '<SettingsField label="Guidance" renderControl={(props) => <ShadcnTextarea {...props} />} />',
  ])('is not: %s', (markup) => {
    expect(rulesOf(markup)).toEqual([])
  })

  it('is somebody else’s when the page has a component of that name', () => {
    expect(
      rulesOf('<Switch checked={on} />', "import { Switch } from './switch'\n"),
    ).toEqual([])
  })
})

describe('a plain control', () => {
  it('is found wherever it stands, and typed state is none', () => {
    expect(
      rulesOf(`{rows.map((row) => <button type="button" key={row}>{row}</button>)}
        <input aria-label="Don't stop" onChange={(event) => (event.target.value > 'a' ? go() : null)} />
        <textarea aria-label="Note" /><select aria-label="Kind" />`),
    ).toEqual(Array(4).fill('plain-control'))
    expect(rulesOf('{useRef<button>(null)}{a <b}')).toEqual([])
  })

  it('may be a hidden field, or a file field behind a button', () => {
    expect(
      rulesOf(
        '<input type="hidden" name="id" /><input ref={file} type={"file"} hidden />',
      ),
    ).toEqual([])
  })

  it('is not one in a comment, and a glob in a string starts none', () => {
    expect(
      rulesOf(
        `{/* <button /> */}<Input aria-label="Files" placeholder="src/**" /><button type="button">dist/**/</button>`,
      ),
    ).toEqual(['plain-control'])
  })

  it('is let through by a comment that says why', () => {
    expect(
      rulesOf(
        '{/* a drag handle. lint-allow plain-control */}\n<button type="button">Drag</button>',
      ),
    ).toEqual([])
  })
})

describe('a file that is let through as a whole', () => {
  const page = (comment: string) =>
    rulesOf(
      `{/* ${comment} */}\n<button type="button">a</button>\n<Press>Delete</Press>\n<button type="button">b</button>`,
    )

  it('is so for the one rule its comment names', () => {
    expect(page('lint-allow-file plain-control: a drawn keyboard')).toEqual([
      'risky-control',
    ])
  })

  // Prevents: a rule switched off for a file, and nobody can tell why.
  it.each([
    'lint-allow-file plain-control',
    'lint-allow-file plain-control:',
    'lint-allow-file drawn-color: a drawn keyboard',
  ])('is not with: %s', (comment) => {
    expect(
      page(comment).filter((rule) => rule === 'plain-control'),
    ).toHaveLength(2)
  })
})

describe('a risky control', () => {
  it.each([
    '<Press>Delete table</Press>',
    '<DropdownMenuItem><Bin /> Remove {name}</DropdownMenuItem>',
    // biome-ignore lint/suspicious/noTemplateCurlyInString: a page's source
    '<IconButton label={`Remove ${name}`}><Bin /></IconButton>',
    '<Press>{busy ? "Deploying…" : "Deploy"}</Press>',
    '<Press><Bin /> {busy ? "Publishing…" : "Publish"} now</Press>',
    '<IconButton label={on ? "Remove access" : "Give access"}><Bin /></IconButton>',
    '<Press>{busy ? "Sending…" : "Send"}</Press>',
  ])('has to say what it does: %s', (markup) => {
    expect(rulesOf(markup)).toEqual(['risky-control'])
  })

  it.each([
    '<Press risky="Deletes the table and its rows">Delete table</Press>',
    '<IconButton risky={false} label="Remove filter"><Bin /></IconButton>',
    '<Press>Undelete</Press>',
    '<Press>Deployments</Press>',
    '<Press>Sender</Press>',
    '<Press>Ask to {busy ? "wait" : "delete"}</Press>',
  ])('is none, or has: %s', (markup) => {
    expect(rulesOf(markup)).toEqual([])
  })
})

describe('what a change adds', () => {
  const plain = (text: string) => `<button type="button">${text}</button>`
  const noted = (markup: string, file: string) =>
    lint(markup).noted.map((finding) => ({ ...finding, file }))

  it('fails no build, not even a strict one', () => {
    expect(lint(plain('a'))).toMatchObject({ errors: [], warnings: [] })
  })

  it('fails the build of a page that asks for every rule', () => {
    lint(plain('a'))
    const { errors, noted } = lintWorkerUi({ root, strict: 'all' })
    expect(errors.map((finding) => finding.rule)).toEqual(['plain-control'])
    expect(noted).toEqual([])
  })

  // Prevents: a new worker whose page starts with the mistakes the old ones have.
  it('only warns about an old page, and fails for a new one', () => {
    const repo = join(root, '../..')
    const git = (...args: string[]) =>
      execFileSync(
        'git',
        ['-c', 'user.name=t', '-c', 'user.email=t@example.com', ...args],
        { cwd: repo },
      )
    const check = () =>
      spawnSync(
        process.execPath,
        [
          resolve('../../packages/console-ui/lint-new.mjs'),
          '--base',
          'HEAD',
          '--warn',
        ],
        { cwd: repo, encoding: 'utf8' },
      )
    writeFileSync(join(root, 'package.json'), '{}')
    lint(plain('a'))
    git('init', '-q')
    git('add', '.')
    git('commit', '-qm', 'base')

    lint(plain('a') + plain('b'))
    expect(check()).toMatchObject({
      status: 0,
      stdout: expect.stringContaining('shop/ui  plain-control: 2, before: 1'),
    })

    // Its worker got another name: still the old page.
    git('mv', 'shop', 'store')
    expect(check()).toMatchObject({
      status: 0,
      stdout: expect.stringContaining('store/ui  plain-control: 2, before: 1'),
    })

    const fresh = join(repo, 'cafe', 'ui')
    mkdirSync(fresh, { recursive: true })
    writeFileSync(join(fresh, 'package.json'), '{}')
    writeFileSync(join(fresh, 'page.tsx'), plain('a'))
    expect(check()).toMatchObject({
      status: 1,
      stdout: expect.stringContaining(
        'cafe/ui  plain-control: 1, and the page is new',
      ),
    })
  })

  it('is told from what was there, over the whole page', () => {
    const before = noted(plain('a') + plain('b'), 'page.tsx')
    expect(added(before, before)).toEqual([])
    // Moved to another file, or repaired.
    expect(
      added(before, noted(plain('a') + plain('b'), 'src/row.tsx')),
    ).toEqual([])
    expect(added(before, before.slice(1))).toEqual([])
    const more = [...before, ...noted(plain('c'), 'src/row.tsx')]
    expect(added(before, more)).toEqual([
      { rule: 'plain-control', before: 2, after: 3, findings: more.slice(2) },
    ])
    expect(added([], before)[0].findings).toHaveLength(2)
  })
})
