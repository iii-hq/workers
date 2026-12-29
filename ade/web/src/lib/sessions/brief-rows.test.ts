import { briefOf } from '@iii-dev/console-ui/result-brief'
import { describe, expect, it } from 'vitest'
import { resultSummary } from '@/components/function-call/row-summary'
import { collectChatImageSources } from '@/lib/chat-aside'
import type { FunctionCallRenderer } from '@/types/injectable-ui'
import { briefCall } from './brief-call.fixtures'
import { briefFunctions, briefOutput, OWN_BRIEF_ROWS } from './brief-rows'
import { outputs } from './brief-rows.fixtures'

const renderer = (
  extra: Partial<FunctionCallRenderer>,
): FunctionCallRenderer => ({
  id: 'orders/page.js#calls',
  isMatch: (functionId) => functionId === 'orders::list',
  tryRender: () => null,
  ...extra,
})

describe('the calls the console words itself', () => {
  it('has outputs of each to compare', () => {
    expect(Object.keys(outputs).sort()).toEqual([...OWN_BRIEF_ROWS].sort())
  })

  it.each(
    Object.entries(outputs).flatMap(([name, all]) =>
      all.map((details) => ({ name, details })),
    ),
  )('says the same of $name from a brief', ({ name, details }) => {
    expect(briefFunctions([])).toContain(name)
    const { whole, closed, opened } = briefCall(name, details)
    expect(closed.brief).toBeDefined()
    expect(closed).toMatchObject({
      functionId: whole.functionId,
      input: whole.input,
      running: false,
      unloaded: true,
    })
    expect(resultSummary(briefOutput(closed.brief))).toBe(
      resultSummary(whole.output),
    )
    expect(opened.output).toEqual(whole.output)
  })

  it('shows a picture from content in the Images panel before opening', () => {
    const data = 'A'.repeat(4000)
    const { closed } = briefCall(
      'shell::exec',
      { exit_code: 0 },
      'shell::exec',
      [{ type: 'image', mime: 'image/png', data }],
    )
    expect(collectChatImageSources([closed])).toMatchObject([
      { image: { dataUrl: `data:image/png;base64,${data}` } },
    ])
    expect(closed.brief).toBeUndefined()
  })

  it('keeps short, empty and failed answers whole', () => {
    expect(briefOf({ content: [], details: null })).toBeNull()
    expect(briefOf({ content: [], details: { rows: [] } })).toBeNull()
    const content = [{ type: 'text', text: 'failure'.repeat(1000) }]
    for (const details of [
      { exit_code: 1 },
      { job: { exit_code: null } },
      { ok: false, failed: 1, results: [] },
      { error: 'invalid query' },
      { success: false },
    ]) {
      expect(briefOf({ content, details })).toBeNull()
    }
  })

  it('keeps the words for odd answers with no list, one list or several', () => {
    const content = [{ type: 'text', text: 'line\n'.repeat(4000) }]
    for (const details of [
      null,
      'just text',
      [null, {}, 1],
      { matches: [], total: 18 },
      { rows: [], columns: [], total: 18 },
      { status: 'up_to_date', children: [] },
    ]) {
      const brief = briefOf({ content, details })
      expect(brief).not.toBeNull()
      expect(resultSummary(brief)).toEqual(resultSummary({ content, details }))
    }
  })
})

describe('briefFunctions', () => {
  it('asks for the console rows, and for those a renderer names', () => {
    expect(briefFunctions([])).toEqual(OWN_BRIEF_ROWS)
    const named = renderer({ rowFromBrief: ['orders::list'] })
    expect(briefFunctions([named])).toContain('orders::list')
  })

  it('does not guess about images, dynamic tools or unknown cards', () => {
    const names = briefFunctions([])
    for (const name of [
      'web::fetch',
      'browser::screenshot',
      'browser::screenshot-url',
      'browser::render-pdf-page',
      'github::pr::artifact-media',
      'mcp::example::tool',
      'orders::list',
    ]) {
      expect(names).not.toContain(name)
    }
  })

  it('leaves one whole until everybody who words it agrees', () => {
    const named = renderer({ rowFromBrief: ['orders::list'] })
    const words = { rowSummary: () => null }
    expect(briefFunctions([named, renderer({})])).toContain('orders::list')
    expect(briefFunctions([named, renderer(words)])).not.toContain(
      'orders::list',
    )
    // A worker that begins to word the console's own rows has not agreed yet.
    const coder = renderer({
      ...words,
      isMatch: (functionId) => functionId === 'coder::search',
    })
    expect(briefFunctions([coder])).not.toContain('coder::search')
    expect(briefFunctions([coder])).toContain('coder::read-file')
  })

  it('leaves one whole that stays on show, or whose owner cannot be asked', () => {
    const shown = renderer({
      rowFromBrief: ['orders::list'],
      metadata: { display: true },
    })
    expect(briefFunctions([shown])).not.toContain('orders::list')
    const broken = renderer({
      rowSummary: () => null,
      isMatch: () => {
        throw new Error('no')
      },
    })
    expect(briefFunctions([broken])).toEqual([])
  })

  // It is asked before every read of a chat: a throw here would load none.
  it('takes no harm from a renderer that names them in another shape', () => {
    for (const rowFromBrief of [true, new Set(['orders::list']), {}, [7]])
      expect(
        briefFunctions([
          renderer({ rowSummary: () => null, rowFromBrief } as never),
        ]),
      ).toEqual(OWN_BRIEF_ROWS)
  })
})
