import { readdirSync, readFileSync } from 'node:fs'
import { fileURLToPath, URL } from 'node:url'
import { expect, it } from 'vitest'
import { OWN_CSS_PLACES } from './own-css'

const src = fileURLToPath(new URL('../../', import.meta.url))
const read = (file: string) => readFileSync(`${src}${file}`, 'utf8')

/** How often each file says `data-own-css`, `-off` aside: in whatever way a
 *  mark is written, its file and its number are here. */
function marks(): Record<string, number> {
  const found: Record<string, number> = {}
  for (const file of readdirSync(src, { recursive: true, encoding: 'utf8' })) {
    if (!/\.tsx?$/.test(file) || /\.(test|stories)\./.test(file)) continue
    // The setting itself and its rules.
    if (/^lib\/own-css\/|\/OwnCssRow\.tsx$/.test(file)) continue
    const count = read(file).match(/data-own-css(?!-off)/g)?.length
    if (count) found[file] = count
  }
  return found
}

// Whoever adds one: nothing in there may ask the person to decide something,
// or it carries `data-own-css-off`.
it('reaches these places and no other', () => {
  expect(marks()).toEqual({
    'components/chat/LexicalShell.tsx': 1,
    'components/chat/Message.tsx': 2,
    'components/sidebar/ConversationSidebar.tsx': 1,
  })
  expect(Object.keys(OWN_CSS_PLACES)).toHaveLength(4)
})

it('a call carries the sign that keeps rules out, however it is drawn', () => {
  const card = read('components/function-call/FunctionCallCard.tsx')
  const roots = card.match(/className="[^"]*\bchat-tool-row"/g) ?? []
  expect(roots.length).toBeGreaterThan(0)
  for (const root of roots) expect(root).toContain('function-call-surface')
  expect(read('lib/own-css/own-css.ts')).toContain("'.function-call-surface,")
})
