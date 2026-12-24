/**
 * From T3 Code (packages/client-runtime/src/state/subagentDisplay.test.ts at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 */
import { describe, expect, it } from 'vitest'
import type { TranscriptItem } from '@/lib/sessions/types'
import { lastWords } from './last-words'
import { subagentCardPreview } from './subagentDisplay'

describe('subagent card text', () => {
  it('cuts long previews without splitting a grapheme', () => {
    const preview = (prefix: string, grapheme: string) =>
      subagentCardPreview(`${prefix}${grapheme}${'x'.repeat(9)}`)
    expect(preview('a'.repeat(278), '🇺🇸')).toBe(`${'a'.repeat(278)}…`)
    expect(preview('a'.repeat(276), '👩‍💻')).toBe(`${'a'.repeat(276)}…`)
    expect(preview('a'.repeat(279), 'e\u0301')).toBe(`${'a'.repeat(279)}…`)
  })

  it('drops Markdown syntax and keeps the words', () => {
    expect(
      subagentCardPreview(
        'Summary.\n\n## Follow-up\n**Result:** fixed *all* of `snake_case`\n- see [docs](https://a.dev)',
      ),
    ).toBe('Summary. Follow-up Result: fixed all of snake_case see docs')
    expect(subagentCardPreview('_Reading_ files')).toBe('Reading files')
  })

  it('keeps characters that are not Markdown syntax', () => {
    for (const literal of [
      'The parser treats # as a comment marker.',
      'Issue #12: 2 * 3 * 4 = 24 and a*b*c',
      'Matched src/**/*.ts and test/**/*.ts, then *.ts,*.js',
      'Renamed my_var_name in __init__.py and _private_ones',
    ]) {
      expect(subagentCardPreview(literal)).toBe(literal)
    }
    expect(
      subagentCardPreview('**Added** `__init__.py` under `src/**/*.ts`'),
    ).toBe('Added __init__.py under src/**/*.ts')
  })
})

describe('the last words of a transcript', () => {
  const said = (text: string, role = 'assistant') =>
    ({
      entry_id: text,
      message: { role, content: [{ type: 'text', text }], timestamp: 1 },
    }) as TranscriptItem

  it('are the last text an agent wrote', () => {
    expect(lastWords([said('One.'), said('Two.'), said('Me', 'user')])).toBe(
      'Two.',
    )
    expect(lastWords([said('ok'), said('  ')])).toBe('ok')
    expect(lastWords([said('Me', 'user')])).toBeNull()
  })
})
