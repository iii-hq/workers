/**
 * The page check's rules about colours (`packages/console-ui/color-rules.mjs`):
 * a theme changes the console's tokens, and a colour written out stays.
 */
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { lintWorkerUi } from '@iii-dev/console-ui/lint-worker-ui'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'

let root: string

beforeEach(() => {
  root = join(mkdtempSync(join(tmpdir(), 'page-colors-')), 'shop', 'ui')
})
afterEach(() => rmSync(join(root, '../..'), { recursive: true }))

function rulesIn(file: string, text: string) {
  const path = join(root, file)
  mkdirSync(dirname(path), { recursive: true })
  writeFileSync(path, text)
  const { errors, warnings, noted } = lintWorkerUi({ root, strict: true })
  return [...errors, ...warnings, ...noted].map((finding) => finding.rule)
}
const css = (declaration: string) =>
  rulesIn('styles.css', `[data-iii-ui="shop"] .row { ${declaration}; }\n`)
const script = (code: string, file = 'src/page.tsx') => rulesIn(file, code)

describe('a colour written out in CSS', () => {
  it.each([
    'color: white',
    'background: linear-gradient(red, var(--color-bg))',
    'border: 1px solid DarkSlateGray',
    'fill: oklch(0.6 0.1 20)',
    'box-shadow: inset 0 0 0 1px black, var(--shadow-raised)',
    '--row-tint: oklch(0.6 0.1 20)',
  ])('is found: %s', (declaration) => {
    expect(css(declaration)).toContain('drawn-color')
  })

  it.each([
    'color: var(--color-ink)',
    'color: var(--color-ink, white)',
    'color: var(--a, var(--b, rebeccapurple))',
    'color: oklch(from var(--color-ok) l c h / 0.2)',
    'background: color-mix(in oklab, var(--color-ok) 10%, white)',
    'color: currentColor',
    'background: transparent',
    'background: url("red.png")',
    'grid-area: red',
    'transition: color 0s',
    '--row-kind: red',
  ])('is not: %s', (declaration) => {
    expect(css(declaration)).not.toContain('drawn-color')
  })

  it("leaves the page's own tokens on its root alone", () => {
    const sheet = '[data-iii-ui="shop"] { --shop-red: oklch(0.6 0.2 20); }\n'
    expect(rulesIn('styles.css', sheet)).toEqual([])
  })
})

describe('a colour written out in a script', () => {
  it.each([
    `const Row = () => <b style={{ margin: 0, color: 'red' }} />`,
    `const Row = () => <b style={{ background: '#fff' }} />`,
    `const look: CSSProperties = { borderColor: "white" }`,
    `context.fillStyle = 'rgba(0, 0, 0, 0.5)'`,
    `const Mark = () => <path fill="white" />`,
    `row.style.background = 'black'`,
    `const line = { stroke: '#123' }`,
    `const tones = ['oklch(0.7 0.1 20)']`,
    `const Row = () => <b style={{ border: '1px solid #ddd' }} />`,
    `const Row = () => <b style={{ boxShadow: '0 1px 2px rgba(0, 0, 0, 0.2)' }} />`,
    `const Row = () => <b style={{ background: 'linear-gradient(#fff, var(--color-bg))' }} />`,
    `const Row = () => <b style={{ color: on ? 'red' : 'var(--color-ink)' }} />`,
    `const Row = () => <b style={{\n  color: on\n    ? 'var(--color-ink)'\n    : 'white',\n}} />`,
    `const Mark = () => <path stroke={on ? 'white' : 'var(--color-ink)'} />`,
    `const Row = () => <b style={{ border: \`1px solid \${on ? 'red' : 'var(--color-edge)'}\` }} />`,
    `row.style.border = '1px solid black'`,
    `const line = { stroke: '#dead' }`,
  ])('is found: %s', (code) => {
    expect(script(code)).toEqual(['drawn-color'])
  })

  it.each([
    `const Row = () => <b style={{ color: 'var(--color-ink)' }} />`,
    `const Row = () => <b data-color="teal" />`,
    `setColor(project ? project.color : 'blue')`,
    `const project = { name: 'Backend', color: 'blue' }`,
    `const issue = '#1292'`,
    `const Field = () => <input aria-label="Issue" placeholder="#1292" />`,
    `const ink = read('--color-ink') || '#888'`,
    `const ink = color('--color-ink', '#888888')`,
    `// the old one was '#ff0000'`,
    `const text = 'red'`,
    `const Row = () => <b style={{ border: '1px solid var(--color-edge)' }} />`,
    `const Row = () => <b style={{ color: 'oklch(from var(--color-ok) l c h / 0.2)' }} />`,
    `const Row = () => <b style={{ background: 'color-mix(in oklab, var(--color-ok) 10%, white)' }} />`,
    `const Row = () => <b style={{ color: tone === 'red' ? 'var(--color-alert)' : 'var(--color-ink)' }} />`,
    `const Row = () => <b style={{ flex: 1 }} title="red" />`,
    `const Link = () => <a href="#add">Add</a>`,
    `const more = { href: '#fade', id: '#dead' }`,
    `const box = document.querySelector('#dead')`,
    `if (location.hash === '#face') open()`,
    `const Dot = () => <ProjectDot color="teal" />`,
    `const project = { color: on ? 'blue' : 'red' }`,
  ])('is not: %s', (code) => {
    expect(script(code)).not.toContain('drawn-color')
  })

  it('leaves a logo its colours', () => {
    const mark = `export const Mark = { color: '#f38020' }`
    expect(script(mark, 'src/marks.ts')).toEqual([])
    expect(script(mark, 'src/logos/cloud.ts')).toEqual([])
  })

  it('can be allowed with a reason', () => {
    const code = `// lint-allow drawn-color: a terminal's own white\nconst white = '#ffffff'\n`
    expect(script(code)).toEqual([])
  })
})

it('takes a very long file in its stride', () => {
  const start = performance.now()
  script(
    `const a = [${"'x', ".repeat(200_000)}]\nstyle={{ ${'a: 1, '.repeat(50_000)}`,
  )
  css(`background: ${'('.repeat(100_000)}`)
  expect(performance.now() - start).toBeLessThan(5000)
})
