import type { LexicalEditor } from 'lexical'
import { describe, expect, it } from 'vitest'
import {
  type AtSnapshot,
  type AtTrigger,
  continueAtTrigger,
  settleAtSearch,
} from '@/lib/mentions/at-trigger'
import { hashTriggerFn } from './FileMentionsPlugin'
import { atTriggerFn } from './MentionsPlugin'

const editor = {} as LexicalEditor

describe('atTriggerFn', () => {
  it('opens on a bare @ and keeps ids and paths whole', () => {
    expect(atTriggerFn('@', editor)).toEqual({
      leadOffset: 0,
      matchingString: '',
      replaceableString: '@',
    })
    expect(atTriggerFn('run @shell::exec', editor)).toEqual({
      leadOffset: 4,
      matchingString: 'shell::exec',
      replaceableString: '@shell::exec',
    })
    expect(
      atTriggerFn('see @src/lib/a-b.test.ts', editor)?.matchingString,
    ).toBe('src/lib/a-b.test.ts')
    expect(atTriggerFn('(@x', editor)?.leadOffset).toBe(1)
  })

  it('stays closed inside words and after a space', () => {
    expect(atTriggerFn('mail me@example.com', editor)).toBeNull()
    expect(atTriggerFn('@shell ', editor)).toBeNull()
    expect(atTriggerFn('@a)', editor)).toBeNull()
  })

  it('keeps a scoped @worker: search open across spaces', () => {
    expect(atTriggerFn('ask @kanban:fix login', editor)).toEqual({
      leadOffset: 4,
      matchingString: 'kanban:fix login',
      replaceableString: '@kanban:fix login',
    })
    expect(atTriggerFn('@kanban:', editor)?.matchingString).toBe('kanban:')
    // A function id is not a scope: it stays one space-free word.
    expect(atTriggerFn('@kanban::ticket::get', editor)?.matchingString).toBe(
      'kanban::ticket::get',
    )
    expect(atTriggerFn('@kanban::ticket get', editor)).toBeNull()
  })
})

/** Types one text after the other, the caret at the end. */
function typed(...texts: string[]): AtSnapshot | null {
  let last: AtSnapshot | null = null
  for (const text of texts) {
    const at = { block: 1, text, caret: text.length }
    const trigger = continueAtTrigger(atTriggerFn(text, editor), at, last)
    last = trigger && { ...at, trigger }
  }
  return last
}

describe('continueAtTrigger', () => {
  it('goes on past a space and replaces the whole typed text', () => {
    expect(typed('see @Fix', 'see @Fix ', 'see @Fix login')?.trigger).toEqual({
      leadOffset: 4,
      matchingString: 'Fix login',
      replaceableString: '@Fix login',
      searchQuery: 'Fix',
    })
    expect(
      typed('@fix', '@fix(', '@fix(ade): login')?.trigger.matchingString,
    ).toBe('fix(ade): login')
  })

  it('is the plain trigger again once the space is deleted', () => {
    expect(typed('@Fix', '@Fix ', '@Fix')?.trigger).toEqual(
      atTriggerFn('@Fix', editor),
    )
  })

  it('goes on through a time in a name', () => {
    const open = typed('@Standup', '@Standup ', '@Standup 10:3')
    expect(open?.trigger.matchingString).toBe('Standup 10:3')
  })

  it.each([
    ['text that was there already', ['see @Fix login']],
    ['an email address', ['write to a@b.com', 'write to a@b.com now']],
    ['a second @', ['@anna', '@anna and', '@anna and bob@b.com']],
    ['a space right after the @', ['@', '@ ']],
    ['a new line', ['@Fix', '@Fix login', '@Fix login\n']],
    ['a line of a file', ['@My', '@My File', '@My File.ts:12']],
    ['its closing bracket', ['(@My', '(@My File', '(@My File)']],
    ['a bracket in a scoped search', ['@kanban:fix', '@kanban:fix (']],
  ])('ends at %s', (_, texts) => {
    expect(typed(...texts)).toBeNull()
  })

  it('ends when the caret leaves the end of the text', () => {
    const open = typed('@Fix', '@Fix login')
    const text = '@Fix login'
    expect(continueAtTrigger(null, { block: 1, text, caret: 7 }, open)).toBe(
      null,
    )
    // Back to an `@` in the middle and to the end of the line again.
    const line = '@Fix login please'
    const middle = continueAtTrigger(
      atTriggerFn('@Fix', editor),
      { block: 1, text: line, caret: 4 },
      null,
    ) as AtTrigger
    expect(
      continueAtTrigger(
        null,
        { block: 1, text: line, caret: line.length },
        { block: 1, text: line, caret: 4, trigger: middle },
      ),
    ).toBeNull()
  })

  it('never goes on in another paragraph', () => {
    expect(
      continueAtTrigger(
        null,
        { block: 2, text: '@Fix login', caret: 10 },
        typed('@Fix'),
      ),
    ).toBeNull()
  })
})

describe('settleAtSearch', () => {
  it('searches the whole text once a name goes on with it', () => {
    const { trigger, fits } = settleAtSearch({
      trigger: typed('@fix', '@fix log')?.trigger ?? null,
      names: ['src/fixtures/login.ts', 'Fix login'],
      pending: false,
    })
    expect(trigger?.matchingString).toBe('fix log')
    expect(trigger?.searchQuery).toBeUndefined()
    expect(fits('Fix login')).toBe(true)
    expect(fits('src/fixtures/login.ts')).toBe(false)
  })

  it('searches one more word of prose, then ends', () => {
    const names = ['src/fixtures/can.ts']
    const open = typed('@Fix', '@Fix can')
    const { trigger } = settleAtSearch({
      trigger: open?.trigger ?? null,
      names,
      pending: false,
    })
    expect(trigger?.searchQuery).toBe('Fix can')

    const text = '@Fix can you'
    const next = continueAtTrigger(
      null,
      { block: 1, text, caret: text.length },
      open && trigger && { ...open, trigger },
    )
    expect(next?.searchQuery).toBe('Fix can')
    expect(
      settleAtSearch({ trigger: next, names, pending: false }).trigger,
    ).toBeNull()
  })

  it('waits for a slow answer and offers nothing that does not fit', () => {
    const trigger = typed('@Fix', '@Fix ', '@Fix the tests')?.trigger ?? null
    const waiting = settleAtSearch({ trigger, names: [], pending: true })
    expect(waiting.trigger).toBe(trigger)
    expect(trigger?.searchQuery).toBe('Fix')
    const { fits } = settleAtSearch({
      trigger,
      names: ['Fix login'],
      pending: false,
    })
    expect(fits('Fix login')).toBe(false)
  })

  it('ends at the space when nothing was found', () => {
    const trigger = typed('@anna', '@anna ')?.trigger ?? null
    expect(
      settleAtSearch({ trigger, names: [], pending: false }).trigger,
    ).toBeNull()
  })

  it.each([
    ['don\u2019t me', "Don't merge yet", true],
    ['CAFE me', 'Caf\u00e9 menu', true],
    ['strasse n', 'Stra\u00dfe nach S\u00fcden', true],
    ['release (', 'Release (old)', true],
    ['fix  l', 'Fix login', false],
  ])('compares %s with %s', (text, name, fits) => {
    const settled = settleAtSearch({
      trigger: {
        leadOffset: 0,
        matchingString: text,
        replaceableString: `@${text}`,
      },
      names: [name],
      pending: false,
    })
    expect(settled.fits(name)).toBe(fits)
  })
})

describe('hashTriggerFn', () => {
  it('needs one character so headings never flash the menu', () => {
    expect(hashTriggerFn('#', editor)).toBeNull()
    expect(hashTriggerFn('# heading', editor)).toBeNull()
    expect(hashTriggerFn('see #src/a.ts', editor)).toEqual({
      leadOffset: 4,
      matchingString: 'src/a.ts',
      replaceableString: '#src/a.ts',
    })
  })
})
