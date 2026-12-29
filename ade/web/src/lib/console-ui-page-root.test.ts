/** The page check's rule about the console's own root (`packages/console-ui/root-rule.mjs`). */
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { lintWorkerUi } from '@iii-dev/console-ui/lint-worker-ui'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'

let root: string

beforeEach(() => {
  root = join(mkdtempSync(join(tmpdir(), 'page-root-')), 'shop', 'ui')
})
afterEach(() => rmSync(join(root, '../..'), { recursive: true }))

function script(code: string, file = 'src/page.tsx') {
  const path = join(root, file)
  mkdirSync(dirname(path), { recursive: true })
  writeFileSync(path, code)
  // Not strict: it fails a build everywhere.
  return lintWorkerUi({ root }).errors.map((finding) => finding.rule)
}

describe("a page that writes on the console's root", () => {
  it.each([
    `document.documentElement.style.setProperty('--color-ink', ink)`,
    `document.documentElement.dataset.theme = 'dark'`,
    `document.body.classList.add('wide')`,
    `document.body.style.background = tint`,
    `document.documentElement.setAttribute('data-theme-id', id)`,
    `document.documentElement.dataset['theme'] = 'dark'`,
    `document.documentElement?.classList.add('dark')`,
    `document.body.style.fontSize = '20px'`,
    `document.body.style['background'] = tint`,
    `Object.assign(document.body.style, look)`,
    `delete document.documentElement.dataset.theme`,
    `document.body.className += ' wide'`,
    `const root = document.documentElement\nroot.style.setProperty('--color-ink', ink)`,
    `const { body } = document\nconst page = document.body\npage.classList.toggle('wide')`,
  ])('fails: %s', (code) => {
    expect(script(code)).toContain('console-root')
  })

  it.each([
    `const dark = document.documentElement.dataset.theme === 'dark'`,
    `getComputedStyle(document.documentElement).getPropertyValue('--color-ink')`,
    `document.body.append(menu)`,
    `document.body.style.cursor = 'grabbing'`,
    `row.style.setProperty('--row', '1')`,
    `const dark = document.documentElement.dataset['theme'] === 'dark'`,
    `if (document.body.style.color === ink) return`,
    `const same = document.body.style['color'] == ink`,
    `const wide = document.body.classList.contains('wide')`,
    `document.body.style.setProperty('cursor', 'grabbing')`,
    `document.body.style.userSelect = 'none'`,
    `document.documentElement.dataset.shopOpen = '1'`,
    // The same name for something of the page's own, somewhere in the file.
    `const root = document.documentElement\nfunction draw(root) { root.style.color = ink }`,
    `const root = document.documentElement\n{ const root = host.firstChild; root.style.color = ink }`,
    `let root = document.documentElement\nroot = host\nroot.style.color = ink`,
    `const root = document.documentElement.dataset\nroot.style = 1`,
  ])('may: %s', (code) => {
    expect(script(code)).toEqual([])
  })
})

it("leaves a page's fixtures alone, which stand on their own", () => {
  const code = `document.documentElement.dataset.theme = 'dark'`
  expect(script(code, 'fixtures/main.tsx')).toEqual([])
})
