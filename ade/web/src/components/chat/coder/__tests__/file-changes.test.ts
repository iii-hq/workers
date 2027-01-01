import { describe, expect, it } from 'vitest'
import { fileChanges, patchText } from '../file-changes'

describe('fileChanges', () => {
  it('pairs each requested file with its result', () => {
    expect(
      fileChanges(
        'coder::update-file',
        {
          files: [
            {
              path: 'src/a.ts',
              ops: [{ op: 'remove', from_line: 1, to_line: 2 }],
            },
            { path: 'b.ts', ops: [] },
          ],
        },
        {
          content: [],
          details: {
            results: [
              { path: '/work/src/a.ts', success: true, change_id: 'c1' },
              {
                path: 'b.ts',
                success: false,
                error: { code: 'C211', message: 'not found' },
              },
            ],
          },
        },
      ),
    ).toEqual([
      {
        path: 'src/a.ts',
        kind: 'updated',
        absolutePath: '/work/src/a.ts',
        changeId: 'c1',
      },
      { path: 'b.ts', kind: 'updated', error: 'not found' },
    ])
  })

  it('calls a file written over another one an update', () => {
    const files = [
      { path: 'a', content: 'x', overwrite: true },
      { path: 'b', content: 'y' },
    ]
    expect(
      fileChanges('coder::create-file', { files }, undefined)?.map(
        (change) => change.kind,
      ),
    ).toEqual(['updated', 'created'])
  })

  it('reads nothing into another function', () => {
    expect(fileChanges('coder::read-file', { path: 'a' }, {})).toBeNull()
    expect(fileChanges('coder::update-file', { path: 'a' }, {})).toBeNull()
  })
})

describe('patchText', () => {
  it('writes a patch git can read', () => {
    expect(
      patchText(
        { path: '/work/a.ts', kind: 'updated' },
        { before: 'a\nb\nc\n', after: 'a\nB\nc\nd' },
      ),
    ).toBe(
      [
        '--- a/work/a.ts',
        '+++ b/work/a.ts',
        '@@ -1,3 +1,4 @@',
        ' a',
        '-b',
        '+B',
        ' c',
        '+d',
        '\\ No newline at end of file',
        '',
      ].join('\n'),
    )
  })

  it('says a file is new or gone', () => {
    expect(
      patchText({ path: 'a', kind: 'created' }, { before: '', after: 'x\n' }),
    ).toContain('--- /dev/null\n+++ b/a\n')
    expect(
      patchText({ path: 'a', kind: 'deleted' }, { before: 'x\n', after: '' }),
    ).toContain('--- a/a\n+++ /dev/null\n')
  })

  it('is empty when nothing changed', () => {
    expect(
      patchText({ path: 'a', kind: 'updated' }, { before: 'x', after: 'x' }),
    ).toBe('')
  })
})
