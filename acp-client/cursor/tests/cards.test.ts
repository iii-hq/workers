import { expect, test } from 'vitest'
import { cardOf, resultOf } from '../src/cards.ts'
import { plain } from '../src/plain.ts'
import { Updates } from '../src/updates.ts'

const card = (type: string, args: unknown) => cardOf({ type, args }, '/work')
const resultText = (result: unknown) => {
  const { status, content } = resultOf({ type: 'x', result })
  return [status, (content?.[0] as any)?.content.text]
}

test.each([
  ['shell', { command: 'ls -la' }, 'execute', 'ls -la'],
  ['read', { path: 'src/a.ts' }, 'read', 'Read src/a.ts'],
  ['write', { path: '/x/b.ts', fileText: 'hi' }, 'edit', 'Write /x/b.ts'],
  ['edit', { path: 'c.ts' }, 'edit', 'Edit c.ts'],
  ['delete', { path: 'd.ts' }, 'delete', 'Delete d.ts'],
  ['grep', { pattern: 'a.*b' }, 'search', 'Search a.*b'],
  ['grep', { path: 'src', pattern: 'a.*b' }, 'search', 'Search a.*b'],
  ['mcp', { toolName: 'find', providerIdentifier: 'docs', args: {} }, 'other', 'find (docs)'],
  ['task', { description: 'Look around', prompt: 'Do' }, 'think', 'Sub-agent Look around'],
  ['shell', {}, 'execute', 'Command'],
  ['newTool', { a: 1 }, 'other', 'newTool'],
  ['constructor', { a: 1 }, 'other', 'constructor'],
])('%s %j', (type, args, kind, title) => {
  expect(card(type, args)).toMatchObject({ kind, title, rawInput: args })
})

test('a path is found from the folder of the chat', () => {
  expect(card('read', { path: 'src/a.ts' }).locations).toEqual([{ path: '/work/src/a.ts' }])
})

test('line breaks and characters nobody sees show, in the title and in the input', () => {
  const command = 'echo a\nrm\u202e -rf\u200b b\u00a0c\rd \u26a0\ufe0f \ud83d'
  const seen = 'rm<U+202E> -rf<U+200B> b<U+00A0>c<U+000D>d \u26a0\ufe0f <U+D83D>'
  expect(card('shell', { command })).toMatchObject({
    title: `echo a ⏎ ${seen}`,
    rawInput: { command: `echo a\n${seen}` },
  })
})

test('what is too long says how much is missing', () => {
  const { title, rawInput } = card('shell', { command: 'x'.repeat(300 * 1024) })
  expect(title).toMatch(/^x{2000}… \[305200 more characters not shown\]$/)
  expect((rawInput as any).command).toMatch(/x… \[45056 more characters not shown\]$/)
  const many = JSON.stringify(plain(Array.from({ length: 1e6 }, () => 'word')))
  expect(many.length).toBeLessThan(3 * 1024 * 1024)
  expect(many).toContain('[more not shown]')
})

test('no shape of a call breaks its card', () => {
  const cycle: Record<string, unknown> = { type: 'shell' }
  cycle.args = cycle
  const throwing = {
    get args() {
      throw new Error('no')
    },
  }
  const odd = [
    undefined,
    null,
    7,
    'text',
    [],
    {},
    cycle,
    throwing,
    { type: 5, args: 10n },
    { type: 'read', args: { path: 3 } },
  ]
  for (const toolCall of odd) {
    const updates = new Updates('/work')
    for (const type of ['tool-call-started', 'tool-call-completed']) {
      const update = updates.read({ type, callId: 'c', toolCall }) as any
      expect(update.title).toEqual(expect.any(String))
      expect(() => JSON.stringify(update)).not.toThrow()
    }
  }
  expect(new Updates('/work').read({ type: 'tool-call-completed' })).toMatchObject({ toolCallId: 'call-1' })
})

test.each([
  [undefined, 'completed', undefined],
  [{ status: 'success', value: { exitCode: 0, stdout: 'out', stderr: 'err' } }, 'completed', 'out\nerr'],
  [{ status: 'success', value: { exitCode: 2, stdout: '', stderr: 'bad' } }, 'failed', 'Exit code 2\nbad'],
  [{ status: 'success', value: { content: 'the file', totalLines: 1 } }, 'completed', 'the file'],
  [{ status: 'error', error: { message: 'File not found' } }, 'failed', 'File not found'],
  [{ status: 'error', error: 'no' }, 'failed', 'no'],
  [{ status: 'rejected', value: { why: 'x' } }, 'failed', '{\n  "why": "x"\n}'],
  [
    { status: 'success', value: { content: [{ text: { text: 'hi' } }, { image: {} }], isError: true } },
    'failed',
    'hi\n[picture, not shown]',
  ],
  ['only text', 'completed', '"only text"'],
])('result %j', (result, status, text) => {
  expect(resultText(result)).toEqual([status, text])
})
