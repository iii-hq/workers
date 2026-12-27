import assert from 'node:assert/strict'
import test from 'node:test'
import { build } from 'esbuild'
import { indexOfWord, madeUpText, splitEmails, withoutEmails } from './private-text.mjs'

test('the made-up text keeps the shape and nothing else', () => {
  const made = madeUpText('ana.lopez@example.com')
  assert.match(made, /^\w{3}\.\w{5}@\w{7}\.\w{3}$/)
  assert.notEqual(made, 'ana.lopez@example.com')
  assert.equal(madeUpText('ana.lopez@example.com'), made)
  assert.match(madeUpText('+1 555 123 4567'), /^\+\w \w{3} \w{3} \w{4}$/)
})

test('a detail is found by itself, not inside a longer word', () => {
  assert.equal(indexOfWord('this machine, mac', 'mac'), 14)
  assert.equal(indexOfWord('this machine', 'mac'), -1)
})

const hidden = (text) => splitEmails(text).flatMap((part) => (part.hidden ? [part.text] : []))

test('the emails in a text somebody else wrote are found, and nothing of the text is lost', () => {
  for (const [text, emails] of [
    ['fix\n\nSigned-off-by: Ana <ana@example.com>\nCc: bo@example.co.uk', ['ana@example.com', 'bo@example.co.uk']],
    ['by _ana@example.com_ today', ['_ana@example.com']],
    ['ana@example.com--bob, ana@example.com-', ['ana@example.com', 'ana@example.com']],
    ["o'brien@example.com a@example.xn--p1ai", ["o'brien@example.com", 'a@example.xn--p1ai']],
    ['git@github.com:org/repo.git, @bo, a@b, react@19.2.6', []],
    ['ssh://git@github.com/org/repo git@git.example.com:/srv/git/repo.git git@host.example:repo.git', []],
    ['git@example.com:please call', ['git@example.com']],
    ['Ask git@example.com: they know. Or git@example.org.', ['git@example.com', 'git@example.org']],
    ['', []],
  ]) {
    assert.deepEqual(hidden(text), emails)
    assert.equal(splitEmails(text).map((part) => part.text).join(''), text)
  }
  assert.equal(withoutEmails('Revoke ana@example.com now'), 'Revoke email hidden now')
})

test('thousands of emails take no time', () => {
  const text = Array.from({ length: 5000 }, (_, i) => `Cc: person${i}@example.com`).join('\n')
  const start = performance.now()
  assert.equal(hidden(text).length, 5000)
  hidden('a'.repeat(60_000))
  hidden('a@'.repeat(30_000))
  hidden('a.'.repeat(30_000))
  assert.ok(performance.now() - start < 1500)
})

test('it bundles without the console, with the notice of the code it takes', async () => {
  const { outputFiles } = await build({
    stdin: { contents: "export { PrivateText } from './private-text.mjs'", resolveDir: import.meta.dirname },
    bundle: true,
    write: false,
    format: 'esm',
    minify: true,
    external: ['react'],
  })
  assert.match(outputFiles[0].text, /Copyright \(c\) 2026 T3 Tools Inc\./)
  assert.doesNotMatch(outputFiles[0].text, /console-ui"/)
})
