/**
 * A MessageField (catalogue 13) laid out by a real browser, for what jsdom can't tell: it grows by whole lines, the
 * caret stays in view, one undo takes back what the script wrote, and the letters stand where the caret goes. It needs
 * Chrome or Chromium (see chrome.ts); without one it is skipped, and says so.
 */
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { chrome, inChrome } from './chrome'
import { bundleOf } from './helpers'

const APP = `
import { Button, Column, createSignal, defineApp, MessageField, type MessageText, Text } from '@iii-dev/native-ui'
function Root() {
  const [value, setValue] = createSignal<string | MessageText>('')
  const [said, setSaid] = createSignal('')
  return (
    <Column>
      <MessageField padding={[14, 18, 8, 18]} value={value()} onChange={(t) => { setValue(t); setSaid(t) }} />
      <Button testTag="complete" onPress={() => setValue({ text: 'ask @Bianca now', caret: [11, 11] })}>Complete</Button>
      <Text testTag="said">{said()}</Text>
    </Column>
  )
}
defineApp({ catalog: 13, pages: { root: Root } })
`

const LONG = 'The quick brown fox jumps over the lazy dog, and nobody sees it: a pity, they all say, for days on end.'
const word = (text: string, as: string) => (found: string) => ({
  from: text.indexOf(found),
  to: text.indexOf(found) + found.length,
  as,
})
const looks = ['mark', 'strong', 'em', 'strike', 'code', 'link', 'name', 'quote']
const TEXTS = [
  { text: '', look: [] },
  { text: LONG, look: [] },
  // Each look over some words of it, and one over what breaks across lines.
  ...looks.map((as) => ({
    text: LONG,
    look: ['quick brown', 'lazy dog, and nobody sees it', 'days'].map(word(LONG, as)),
  })),
  { text: `${LONG}\n\n${LONG}\n`, look: [] },
  {
    text: `https://example.com/${'a'.repeat(120)}/and-a-name-that-never-ends`,
    look: [{ from: 0, to: 150, as: 'link' }],
  },
  { text: 'a   b      c\td  \n   e 😀 日本語の文章 مرحبا', look: [{ from: 0, to: 6, as: 'code' }] },
]

/** What every host has to pass (packages/native-ui/vectors). */
const { sizes } = JSON.parse(readFileSync(join(import.meta.dirname, '../../native-ui/vectors/field.json'), 'utf8')) as {
  sizes: {
    name: string
    lines: number
    maxLines?: number
    padding?: [number, number]
    scale?: number
    height: number
  }[]
}

describe.skipIf(!chrome)('a MessageField in Chromium', () => {
  it('grows by whole lines, keeps its caret in view, is undone, and draws where it types', {
    timeout: 60_000,
  }, async () => {
    const dir = mkdtempSync(join(tmpdir(), 'nui-page-'))
    try {
      const script = join(dir, 'page.js')
      execFileSync(process.execPath, [
        join(import.meta.dirname, 'build-page.mjs'),
        join(import.meta.dirname, 'field-page.tsx'),
        script,
      ])
      const given = { BUNDLE: await bundleOf(APP), TEXTS, WIDTHS: [140, 233, 320, 411, 640] }
      const inline = (code: string) => code.replaceAll('</script', '<\\/script')
      const said = JSON.parse(
        await inChrome(`<!doctype html><meta charset="utf-8"><style>${readFileSync(join(dir, 'page.css'), 'utf8')}</style><body>
          <script>${inline(
            Object.entries(given)
              .map(([name, value]) => `var ${name} = ${JSON.stringify(value)};`)
              .join('\n'),
          )}</script>
          <script>${inline(readFileSync(script, 'utf8'))}</script>`),
      )
      expect(said.error).toBeUndefined()
      expect(said.heights).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map((lines) => 22 + 24 * Math.min(lines, 8)))
      const plain = sizes.filter((s) => String(s.padding) === '14,8' && s.maxLines === undefined && !s.scale)
      const measured = plain.filter((s) => s.lines > 0 && s.lines <= 10)
      expect(measured.length).toBeGreaterThan(3)
      expect(measured.map((s) => said.heights[s.lines - 1])).toEqual(measured.map((s) => s.height))
      expect([said.atTheEnd, said.back, said.atTheStart]).toEqual([true, true, true])
      expect(said.written).toEqual(['ask @Bianca now', 11, 'ask @Bianca now'])
      expect(said.undone).toEqual(['ask @bi now', 'ask @bi now', 'ask @bi now'])
      expect(said.uneven).toEqual([])
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
})
