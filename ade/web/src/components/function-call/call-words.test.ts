import { describe, expect, it } from 'vitest'
import { callWords, splitSummaryLine, testTotals } from './call-words'

const ran = (command: string, exit_code: number, stdout = '') =>
  callWords(
    'shell::exec',
    { command },
    { exit_code, stdout, stderr: '', timed_out: false },
  )

describe('callWords', () => {
  it('names a file call by its verb and its file, and counts the lines', () => {
    const edited = callWords(
      'coder::update-file',
      {
        files: [
          {
            path: '/work/api/src/retry.ts',
            ops: [
              {
                op: 'update_lines',
                from_line: 4,
                to_line: 6,
                content: '1\n2\n3\n4\n5\n6\n',
              },
            ],
          },
        ],
      },
      { results: [{ success: true, path: '/work/api/src/retry.ts' }] },
    )
    expect(edited.title).toBe('Edited')
    expect(edited.object).toBe('retry.ts')
    expect(edited.objectTitle).toBe('/work/api/src/retry.ts')
    expect(edited.outcome).toEqual([
      { text: '+6', tone: 'ok' },
      { text: '−3', tone: 'alert' },
    ])
  })

  it('says how a command ended: its tests, a check, or its code in red', () => {
    const tests = ran('npm test', 0, 'Tests  14 passed (14)')
    expect([tests.title, tests.object, tests.glyph]).toEqual([
      'Ran',
      'npm test',
      'command',
    ])
    expect(tests.outcome.map((part) => part.text)).toEqual(['14 passed'])
    expect(tests.passed).toBe(true)
    expect(ran('make', 0).passed).toBe(true)
    const broken = ran('make', 2)
    expect(broken.failed).toBe(true)
    expect(broken.outcome).toEqual([{ text: 'Exited 2', tone: 'alert' }])
  })

  it('does not say a call did what it only asked for, or failed to do', () => {
    const input = { files: [{ path: 'src/a.ts', content: 'x' }] }
    const title = (output: unknown, running?: boolean | 'asked') =>
      callWords('coder::create-file', input, output, running).title
    expect(title(undefined, 'asked')).toBe('Create')
    expect(title(undefined, true)).toBe('Creating')
    expect(title({ results: [{ success: true }] })).toBe('Created')
    expect(title({ results: [{ success: false }] })).toBe('Create')
    // A command that exits with an error did run.
    expect(ran('make', 2).title).toBe('Ran')
  })

  it('says who was sent', () => {
    const sent = (input: unknown) => {
      const words = callWords('harness::spawn', input, { session_id: 's' })
      return [words.title, words.object]
    }
    expect(
      sent({ task: 'Look', subagent_display: { name: 'Searcher' } }),
    ).toEqual(['Sent a sub-agent', 'Searcher'])
    expect(sent({ task: 'Look' })).toEqual(['Sent a sub-agent', undefined])
  })

  it('leaves a function it has no words for to its id', () => {
    const words = callWords('billing::charge', { amount: 1 }, { ok: true })
    expect(words.title).toBeUndefined()
    expect(words.outcome).toEqual([])
    expect(words.failed).toBe(false)
  })
})

describe('testTotals', () => {
  it('reads the totals under a run, and nothing out of other text', () => {
    expect(testTotals('Tests  2 failed | 12 passed (14)')).toMatchObject({
      failed: 2,
      passed: 12,
    })
    expect(testTotals('listening on :3000')).toBeNull()
  })
})

describe('splitSummaryLine', () => {
  it("moves how it ended out of a worker's own line", () => {
    expect(splitSummaryLine('exit 0 · make')).toEqual({
      outcome: [],
      passed: true,
      rest: 'make',
    })
    expect(splitSummaryLine('failed')).toEqual({
      outcome: [{ text: 'Failed', tone: 'alert' }],
      passed: false,
    })
    expect(splitSummaryLine('exit strategy')).toEqual({
      outcome: [],
      passed: false,
      rest: 'exit strategy',
    })
  })
})
