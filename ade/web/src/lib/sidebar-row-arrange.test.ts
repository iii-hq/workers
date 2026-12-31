import { describe, expect, it } from 'vitest'
import {
  type AgentRowChange,
  arrangeSidebarRows,
  parseAgentRowChange,
  writtenSidebarRowLayout,
} from './sidebar-row-arrange'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  DEFAULT_STORED_SIDEBAR_ROW_LAYOUT,
  isDefaultSidebarRowLayout,
  resolveSidebarRowLayout,
  type SidebarRowLayout,
  type SidebarRowLine,
} from './sidebar-row-layout'

/** What the worker sends for a change with these fields. */
function sent(fields: Record<string, unknown>): AgentRowChange {
  const change = parseAgentRowChange({
    id: 'change-1',
    session_id: 'chat',
    items: [],
    reset: false,
    ...fields,
  })
  if (!change) throw new Error('nothing in it could be read')
  return change
}

const arrange = (layout: SidebarRowLayout, fields: Record<string, unknown>) =>
  arrangeSidebarRows(layout, sent(fields)).layout

const ids = (layout: SidebarRowLayout, line: SidebarRowLine) =>
  layout[line].map(({ id }) => id)

const standard = DEFAULT_SIDEBAR_ROW_LAYOUT

/** One a person made: two spacers on a line, hidden items, the items iii
 *  doesn't offer in odd places. */
const persons = resolveSidebarRowLayout({
  top: ['spacer', 'title:wrap', 'terminals', 'spacer', 'issues'],
  middle: ['projectName', 'environment:compact'],
  bottom: ['agents', 'spacer', 'subagents'],
  hidden: ['pullRequest', 'time', 'projectIcon'],
  keep: ['middle', 'bottom'],
})

describe('what an agent names', () => {
  it('moves, and the rest stays', () => {
    const next = arrange(standard, {
      items: [{ item: 'pull_request', line: 'top', at: 0 }],
    })
    expect(ids(next, 'top')).toEqual([
      'pullRequest',
      'projectIcon',
      'projectName',
      'spacer',
      'time',
    ])
    expect(ids(next, 'bottom')).toEqual([
      'environment',
      'spacer',
      'terminals',
      'subagents',
      'issues',
      'agents',
    ])
    expect(next.middle).toEqual(standard.middle)
  })

  it('goes in one after the other: at a place, before an item, or at the end', () => {
    const next = arrange(standard, {
      items: [
        { item: 'harness', line: 'top', before: 'time' },
        { item: 'issues', line: 'top', before: 'harness' },
        { item: 'sub_agents', line: 'top' },
        { item: 'project_icon', line: 'middle' },
        { item: 'project_name', line: 'middle', at: 99 },
        { item: 'pull_request', line: 'hidden' },
      ],
    })
    expect(ids(next, 'top')).toEqual([
      'spacer',
      'issues',
      'agents',
      'subagents',
      'time',
    ])
    expect(ids(next, 'middle')).toEqual(['title', 'projectIcon', 'projectName'])
    expect(ids(next, 'hidden')).toEqual(['pullRequest'])
  })

  it('says where one has nothing to stand in front of', () => {
    const unplaced = (...items: Record<string, unknown>[]) =>
      arrangeSidebarRows(standard, sent({ items })).unplaced
    const issues = { item: 'issues', line: 'top', before: 'title' }
    const there = ['project_icon', 'project_name', 'spacer', 'time']
    expect(unplaced(issues)).toEqual({ ...issues, there })
    // It counts what is there when its turn comes.
    const title = { item: 'title', line: 'top', at: 0 }
    expect(unplaced(title, issues)).toBeUndefined()
    expect(unplaced(issues, title)).toEqual({ ...issues, there })
    const time = { item: 'time', line: 'hidden' }
    const beforeTime = { item: 'harness', line: 'top', before: 'time' }
    expect(unplaced(time, beforeTime)).toMatchObject({ before: 'time' })
    expect(unplaced({ ...title, at: undefined, before: 'title' })).toEqual({
      item: 'title',
      line: 'top',
      before: 'title',
      there,
    })
  })

  it('goes in front of a time that ends the line, when no place is given', () => {
    const next = arrange(standard, {
      items: [
        { item: 'pull_request', line: 'top' },
        { item: 'issues', line: 'top' },
        { item: 'harness', line: 'middle' },
      ],
    })
    expect(ids(next, 'top')).toEqual([
      'projectIcon',
      'projectName',
      'spacer',
      'pullRequest',
      'issues',
      'time',
    ])
    expect(ids(next, 'middle')).toEqual(['title', 'agents'])
    // The time itself ends a line, and only one that ends it counts.
    const moved = arrange(standard, {
      items: [
        { item: 'time', line: 'middle' },
        { item: 'issues', line: 'middle', at: 2 },
        { item: 'harness', line: 'middle' },
      ],
    })
    expect(ids(moved, 'middle')).toEqual(['title', 'time', 'issues', 'agents'])
  })

  it('can be the time, also to hide it', () => {
    const next = arrange(standard, {
      items: [{ item: 'time', line: 'hidden' }],
    })
    expect(ids(next, 'hidden')).toEqual(['time'])
  })

  it('replaces the spacers of a line where it names one, and no others', () => {
    const next = arrange(persons, {
      items: [
        { item: 'spacer', line: 'top', before: 'issues' },
        { item: 'spacer', line: 'middle', at: 0 },
        { item: 'spacer', line: 'middle' },
      ],
    })
    expect(ids(next, 'top')).toEqual(['title', 'spacer', 'terminals', 'issues'])
    expect(ids(next, 'middle')).toEqual([
      'spacer',
      'environment',
      'projectName',
      'spacer',
    ])
    expect(ids(next, 'bottom')).toEqual(['agents', 'spacer', 'subagents'])
    const keys = [...next.top, ...next.middle, ...next.bottom].map(
      ({ key }) => key,
    )
    expect(new Set(keys).size).toBe(keys.length)
  })

  it('leaves what iii does not offer on its line and in its form', () => {
    const next = arrange(persons, {
      items: [{ item: 'project_name', line: 'hidden' }],
    })
    expect(next.middle).toEqual([
      { id: 'environment', form: 'compact', key: 'environment' },
    ])
    expect(ids(next, 'top')).toEqual(ids(persons, 'top'))
  })

  it('is the height, the title, or a new start before the rest', () => {
    expect(arrange(standard, { same_height: true }).keepLines).toEqual([
      'middle',
      'bottom',
    ])
    expect(arrange(persons, { same_height: false }).keepLines).toEqual([])
    expect(arrange(standard, { title_wraps: true }).middle[0].form).toBe('wrap')
    // A title that moves still wraps as it did.
    const moved = { items: [{ item: 'title', line: 'bottom' }] }
    expect(arrange(persons, moved).bottom.at(-1)?.form).toBe('wrap')
    expect(arrange(persons, { reset: true })).toEqual(standard)
    const again = arrange(persons, {
      reset: true,
      items: [{ item: 'issues', line: 'hidden' }],
    })
    expect(ids(again, 'hidden')).toEqual(['issues'])
    expect(ids(again, 'top')).toEqual(ids(standard, 'top'))
  })

  it("is iii's own arrangement again once everything is back", () => {
    const away = arrange(standard, {
      items: [{ item: 'issues', line: 'top' }],
    })
    const back = arrange(away, {
      items: [{ item: 'issues', line: 'bottom', before: 'harness' }],
    })
    expect(isDefaultSidebarRowLayout(back)).toBe(true)
    // Also where moving things about left one on the other side of what is not
    // offered, which nobody can see.
    const shifted = resolveSidebarRowLayout({
      ...DEFAULT_STORED_SIDEBAR_ROW_LAYOUT,
      bottom: ['spacer', 'terminals', 'environment', 'subagents', 'agents'],
      hidden: ['issues', 'pullRequest'],
    })
    const restored = arrange(shifted, {
      items: [
        { item: 'pull_request', line: 'bottom', before: 'harness' },
        { item: 'issues', line: 'bottom', before: 'harness' },
      ],
    })
    expect(isDefaultSidebarRowLayout(restored)).toBe(true)
  })
})

describe('the written form', () => {
  it('has every offered item in its place, by the agent’s names', () => {
    expect(writtenSidebarRowLayout(standard)).toEqual({
      items: [
        { item: 'project_icon', line: 'top', at: 0 },
        { item: 'project_name', line: 'top', at: 1 },
        { item: 'spacer', line: 'top', at: 2 },
        { item: 'time', line: 'top', at: 3 },
        { item: 'title', line: 'middle', at: 0 },
        { item: 'spacer', line: 'bottom', at: 0 },
        { item: 'sub_agents', line: 'bottom', at: 1 },
        { item: 'pull_request', line: 'bottom', at: 2 },
        { item: 'issues', line: 'bottom', at: 3 },
        { item: 'harness', line: 'bottom', at: 4 },
      ],
      same_height: false,
      title_wraps: false,
    })
    expect(writtenSidebarRowLayout(persons)).toMatchObject({
      same_height: true,
      title_wraps: true,
    })
  })

  it('changes nothing when it is sent back', () => {
    const layouts = [
      standard,
      persons,
      arrange(persons, { items: [{ item: 'issues', line: 'hidden' }] }),
      resolveSidebarRowLayout({
        top: ['time'],
        middle: ['spacer', 'spacer', 'title'],
        hidden: ['terminals', 'issues', 'environment', 'agents'],
      }),
    ]
    for (const layout of layouts) {
      const written = writtenSidebarRowLayout(layout)
      expect(arrange(layout, { ...written })).toBe(layout)
    }
  })
})

describe('what the wire brings', () => {
  it('is left alone where this browser can not read it', () => {
    const change = sent({
      items: [
        { item: 'weather', line: 'top' },
        { item: 'environment', line: 'top' },
        { item: 'pullRequest', line: 'top' },
        { item: 'issues', line: 'left' },
        { item: 'issues', line: 'top', at: -1 },
        { item: 'issues', line: 'top', at: '0' },
        7,
        null,
        // It isn't the layout's to place, so it has no name.
        { item: 'status', line: 'bottom' },
        // Nobody hides these.
        { item: 'title', line: 'hidden' },
        { item: 'spacer', line: 'hidden' },
        { item: 'harness', line: 'top', before: 'weather' },
      ],
      same_height: 'yes',
    })
    expect(change.items).toEqual([{ id: 'agents', line: 'top' }])
    expect(change.sameHeight).toBeUndefined()
  })

  it('is no change without a name, a chat or anything to do', () => {
    const whole = { id: 'a', session_id: 'b', reset: true }
    expect(parseAgentRowChange(whole)).not.toBeNull()
    for (const wrong of [
      undefined,
      null,
      7,
      [],
      { ...whole, id: 1 },
      { ...whole, session_id: undefined },
      { ...whole, reset: 'yes' },
      { ...whole, reset: false, items: [{ item: 'weather', line: 'top' }] },
      { ...whole, reset: false, items: {} },
    ])
      expect(parseAgentRowChange(wrong)).toBeNull()
  })
})
