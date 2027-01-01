import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'

const read = (path: string) => readFileSync(path, 'utf8')
const SHARED = 'src/components/shadcn'
const TRACES = '../../packages/traces-ui/src/ui/shadcn'

it.each([
  `${SHARED}/popover.tsx`,
  `${SHARED}/dropdown-menu.tsx`,
  `${SHARED}/select.tsx`,
  `${TRACES}/popover.tsx`,
  `${TRACES}/dropdown-menu.tsx`,
  `${TRACES}/select.tsx`,
  'src/components/ui/Selector.tsx',
  'src/components/chat/lexical/FlipMenu.tsx',
  'src/components/workspace/TabStrip.tsx',
])('%s has a surface the page can shine through', (path) => {
  expect(read(path)).toMatch(/\bglass\b/)
})

it.each([
  `${SHARED}/dialog.tsx`,
  `${SHARED}/alert-dialog.tsx`,
  `${SHARED}/sheet.tsx`,
  `${SHARED}/tooltip.tsx`,
  'src/components/chat/Composer.tsx',
])('%s stays solid', (path) => {
  expect(read(path)).not.toMatch(/\bglass\b/)
})

it('keeps the two menus that take a key solid', () => {
  const tag = (path: string, name: string) =>
    new RegExp(`<${name}\\b[\\s\\S]*?className=`).exec(read(path))?.[0]
  const judge = read('src/components/chat/JudgeSetupPill.tsx')
  expect(/<PopoverContent[^>]*>/.exec(judge)?.[0]).toMatch(/\bsolid\b/)
  // The list of models lets the page through, a provider's page doesn't.
  expect(
    tag('src/components/chat/ModelPicker.tsx', 'DropdownMenuContent'),
  ).toContain("solid={activePage !== 'models'}")
})

it("beats a worker's own menu surface, whatever the theme", () => {
  /** Classes, attributes and pseudo-classes: what decides here. */
  const weight = (selector: string) =>
    (selector.match(/\.[a-z-]+|\[[^\]]+\]|:root/g) ?? []).length
  const css = read('src/index.css')
  const ours = /^ +(:root\[data-glass\] [^{]+) \{/m.exec(css)?.[1] ?? ''
  for (const [file, name] of [
    ['../../judge/ui/styles.css', 'judge-ui-session-menu'],
    ['../../kanban/ui/styles.css', 'kb-menu'],
    ['../../kanban/ui/styles.css', 'kb-picker'],
  ]) {
    const theirs = read(file)
      .replace(/\/\*[\s\S]*?\*\//g, '')
      .split(/[{},;]/)
      .map((one) => one.trim())
      .filter((one) =>
        new RegExp(`\\.${name}(?![\\w-])[^ ]*( \\*\\))?$`).test(one),
      )
    expect(theirs.length, name).toBeGreaterThan(0)
    for (const selector of theirs) {
      expect(weight(ours), selector).toBeGreaterThan(weight(selector))
    }
  }
})
