// What the Check place is made of: the findings card (kinds, find, folds, five then Show more), the shared search
// field, the steps your agent is on, and its floating window.
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { AgentFloat, OnItButton, pillWords } from '../AgentFloat'
import { type AgentStep, agentSteps } from '../agentView'
import { CheckFound, FILTER_FROM, type FoundFilter, type FoundRow, filterFound } from '../CheckFound'
import { FilterPill, FindField } from '../Find'
import type { AgentRun } from '../types'
import { btn, click, el, flush, root, text, type, usePage } from './util'

usePage()

const row = (id: string, group: FoundRow['group'], title = id): FoundRow => ({
  id,
  group,
  mark: group === 'note' ? 'note' : 'warn',
  title,
  where: group === 'note' ? 'Note' : 'Warning',
})
const many = (locks: number, warns: number, notes: number) => [
  ...Array.from({ length: locks }, (_, i) => row(`l${i}`, 'lock', `Lock ${i}`)),
  ...Array.from({ length: warns }, (_, i) => row(`w${i}`, 'nolock', `Warning ${i}`)),
  ...Array.from({ length: notes }, (_, i) => row(`n${i}`, 'note', `Note ${i}`)),
]

describe('the findings, narrowed', () => {
  const rows = many(1, 2, 3)
  it('keeps a kind, a word, or both, in the order they came', () => {
    expect(filterFound(rows, 'all', '').map((r) => r.id)).toEqual(rows.map((r) => r.id))
    expect(filterFound(rows, 'nolock', '').map((r) => r.id)).toEqual(['w0', 'w1'])
    expect(filterFound(rows, 'all', ' note 2 ').map((r) => r.id)).toEqual(['n2'])
    expect(filterFound(rows, 'note', 'warning')).toEqual([])
    // The word is looked for in what the list says of a finding, whatever its case.
    expect(filterFound([{ ...row('a', 'note'), explain: 'The Engine section' }], 'all', 'ENGINE')).toHaveLength(1)
  })
})

function Card({
  rows,
  picked = null,
  empty = 'Nothing found.',
}: {
  rows: FoundRow[]
  picked?: string | null
  empty?: string
}) {
  const [filter, setFilter] = useStateOf<FoundFilter>('all')
  const [query, setQuery] = useStateOf('')
  const [at, setAt] = useStateOf<string | null>(picked)
  const shown = filterFound(rows, filter, query)
  return (
    <CheckFound
      rows={rows}
      shown={shown}
      filter={filter}
      onFilter={setFilter}
      query={query}
      onQuery={setQuery}
      picked={at}
      onPick={setAt}
      mark={(m) => <i data-mark={m} />}
      empty={empty}
      detail={<h3 id="iii-cloud-cs-dh">{at ?? 'none'}</h3>}
    />
  )
}

import { useState } from 'react'

const useStateOf = useState as <T>(v: T) => [T, (v: T) => void]
const groups = () => [...el.querySelectorAll('.iii-cloud-cs-fgroup')]
const titles = (g: Element) =>
  [...g.querySelectorAll('.iii-cloud-cs-fname > span:first-child')].map((x) => x.textContent)
const mount = (node: React.ReactNode) => act(async () => root.render(node))

describe('What the check found', () => {
  it('with a few, says the sum in its header and names only the groups it has, without folds or filters', async () => {
    await mount(<Card rows={many(0, 1, 3)} />)
    expect(text()).toContain('None of them locks Deploy')
    expect([...el.querySelectorAll('.iii-cloud-cs-fgroup h3')].map((h) => h.textContent)).toEqual([
      "Doesn't lock Deploy · 1",
      'Notes · 3',
    ])
    expect(el.querySelector('.iii-cloud-fpill')).toBeNull()
    expect(el.querySelector('input[aria-label="Find in the findings"]')).toBeNull()
    await mount(<Card rows={many(2, 0, 0)} />)
    expect(text()).toContain('2 of them lock Deploy')
  })

  it(`from ${FILTER_FROM}: a pill per kind with its count, a find box, and every group named`, async () => {
    await mount(<Card rows={many(0, 2, 4)} />)
    const pills = [...el.querySelectorAll('.iii-cloud-fpill')].map((p) => p.textContent)
    expect(pills).toEqual(['All6', 'Locks Deploy0', 'Warnings2', 'Notes4'])
    expect(el.querySelector('.iii-cloud-fpill[aria-pressed=true]')?.textContent).toBe('All6')
    expect(el.querySelector('input[aria-label="Find in the findings"]')?.getAttribute('placeholder')).toBe('Find in 6')
    // An empty group is named too, folded.
    const heads = [...el.querySelectorAll('.iii-cloud-cs-fhead')]
    expect(heads.map((h) => h.textContent)).toEqual(['Locks Deploy· 0', 'Warnings· 2', 'Notes· 4'])
    expect(heads.map((h) => h.getAttribute('aria-expanded'))).toEqual(['false', 'true', 'true'])
  })

  it('shows five of a group, then "Show N more" opens the rest; what locks Deploy is never behind it', async () => {
    await mount(<Card rows={many(7, 6, 16)} />)
    const [lock, warn, note] = groups()
    expect(titles(lock)).toHaveLength(7)
    expect(lock.querySelector('.iii-cloud-cs-fmore')).toBeNull()
    expect(titles(warn)).toHaveLength(5)
    expect(warn.querySelector('.iii-cloud-cs-fmore')?.textContent).toBe('Show 1 more warning')
    expect(note.querySelector('.iii-cloud-cs-fmore')?.textContent).toBe('Show 11 more notes')
    await click(note.querySelector('.iii-cloud-cs-fmore'))
    expect(titles(groups()[2])).toHaveLength(16)
    expect(groups()[2].querySelector('.iii-cloud-cs-fmore')).toBeNull()
    expect(titles(groups()[1])).toHaveLength(5)
  })

  it('opens the rest by itself for the one in evidence', async () => {
    await mount(<Card rows={many(0, 8, 0)} picked="w7" />)
    expect(titles(groups()[1])).toHaveLength(8)
  })

  it('folds a group by its head and opens it again', async () => {
    await mount(<Card rows={many(0, 6, 2)} />)
    const head = () => el.querySelectorAll('.iii-cloud-cs-fhead')[1] as HTMLElement
    await click(head())
    expect(head().getAttribute('aria-expanded')).toBe('false')
    expect(groups()[1].querySelectorAll('.iii-cloud-cs-found')).toHaveLength(0)
    await click(head())
    expect(groups()[1].querySelectorAll('.iii-cloud-cs-found').length).toBeGreaterThan(0)
  })

  it('narrows by a pill and by a word, says when nothing matches, and picks a row for the detail', async () => {
    await mount(<Card rows={many(0, 6, 6)} />)
    await click(btn('Notes6'))
    expect(groups()).toHaveLength(1)
    expect(el.querySelector('.iii-cloud-fpill[aria-pressed=true]')?.textContent).toBe('Notes6')
    await type(el.querySelector('input[aria-label="Find in the findings"]'), 'note 3')
    expect(groups().flatMap(titles)).toEqual(['Note 3'])
    await click(el.querySelector('.iii-cloud-cs-found'))
    expect(el.querySelector('#iii-cloud-cs-dh')?.textContent).toBe('n3')
    await type(el.querySelector('input[aria-label="Find in the findings"]'), 'nothing like this')
    expect(text()).toContain('Nothing matches.')
    // The header still counts all of them.
    expect(el.querySelector('.iii-cloud-count')?.textContent).toBe('12')
  })

  it('says what it has nothing to list in its own words', async () => {
    await mount(<Card rows={[]} empty="Nothing found so far; the local run may add some." />)
    expect(text()).toContain('Nothing found so far; the local run may add some.')
  })
})

describe('the search field, shared', () => {
  it('says its text on Enter and on leaving, or on every key when live; and follows the page', async () => {
    const said = vi.fn()
    await mount(<FindField label="Search" value="" onCommit={said} />)
    const input = () => el.querySelector('input[aria-label="Search"]') as HTMLInputElement
    await type(input(), 'abc')
    expect(said).not.toHaveBeenCalled()
    await act(async () => void input().dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })))
    expect(said).toHaveBeenLastCalledWith('abc')
    await act(async () => void input().dispatchEvent(new FocusEvent('focusout', { bubbles: true })))
    // Said once: the page's value is still the old one here, so leaving says it again; a page that follows it does not.
    await mount(<FindField label="Search" value="abc" onCommit={said} />)
    said.mockClear()
    await act(async () => void input().dispatchEvent(new FocusEvent('focusout', { bubbles: true })))
    expect(said).not.toHaveBeenCalled()
    await mount(<FindField label="Search" value="" onCommit={said} live />)
    await type(input(), ' x ')
    expect(said).toHaveBeenLastCalledWith('x')
    await mount(<FindField label="Search" value="back" onCommit={said} live />)
    expect(input().value).toBe('back')
  })

  it('a pill says it is on and how many', async () => {
    const on = vi.fn()
    await mount(
      <FilterPill on count={3} onClick={on}>
        Notes
      </FilterPill>,
    )
    expect(el.querySelector('button')?.getAttribute('aria-pressed')).toBe('true')
    await click(el.querySelector('button'))
    expect(on).toHaveBeenCalled()
    await flush()
  })
})

const agent = (state: AgentRun['state'] = 'working'): AgentRun => ({
  handoff_id: 'h1',
  session_id: 's1',
  state,
  started_at: '2026-11-27T10:00:00Z',
  last_activity_at: null,
  steps: 3,
  current: 'edited worker-compose.yaml · +3 −1',
  question: null,
})
const base = {
  agent: agent(),
  found: 22,
  toFix: 6,
  left: 4,
  at: 3,
  fixed: 2,
  where: 'api/worker-compose-prod.yaml:12',
  valuesLeft: 17,
  checked: false,
  env: 'dev',
  may: { may_deploy: true, may_fill: true },
}
const states = (steps: AgentStep[]) => steps.map((s) => `${s.key}:${s.state}`)

describe('the steps your agent is on', () => {
  it('reads the check first, then fixes one by one, sets values, checks again, deploys', () => {
    const steps = agentSteps(base)
    expect(states(steps)).toEqual(['read:done', 'fix:now', 'values:next', 'check:next', 'deploy:next'])
    expect(steps[0].label).toBe('Read the check: 22 findings, 6 to fix')
    expect(steps[1].label).toBe('Fixing problem 3 of 6')
    expect(steps[1].detail).toBe('api/worker-compose-prod.yaml:12 · 2 fixed, committed in its copy')
    expect(steps[2].detail).toBe('17 not set; it asks for the ones only you know')
    expect(steps[4].label).toBe('Deploy to dev')
  })

  it('moves the one going on as each is done', () => {
    expect(states(agentSteps({ ...base, left: 0, fixed: 6 }))).toEqual([
      'read:done',
      'fix:done',
      'values:now',
      'check:next',
      'deploy:next',
    ])
    expect(states(agentSteps({ ...base, left: 0, valuesLeft: 0 }))).toEqual([
      'read:done',
      'fix:done',
      'values:done',
      'check:now',
      'deploy:next',
    ])
    expect(states(agentSteps({ ...base, left: 0, valuesLeft: 0, checked: true })).slice(0, 4)).toEqual([
      'read:done',
      'fix:done',
      'values:done',
      'check:done',
    ])
  })

  it('has no values and no deploy for a plain hand-off, and none done before it starts', () => {
    const plain = agentSteps({ ...base, may: null, agent: agent('starting') })
    expect(states(plain)).toEqual(['read:now', 'fix:next', 'check:next'])
    expect(agentSteps({ ...base, may: { may_deploy: false, may_fill: false } }).map((s) => s.key)).toEqual([
      'read',
      'fix',
      'check',
    ])
    expect(agentSteps({ ...base, at: 0 })[1].label).toBe('Fixing 4 problems')
  })

  it('says its pill in the step going on and how long it has been at it', () => {
    expect(pillWords(agentSteps(base), 'working', '2 min')).toBe('Fixing problem 3 of 6 · 2 min')
    expect(pillWords(agentSteps(base), 'asks', '2 min')).toBe('Waits for your answer · 2 min')
    expect(pillWords([], 'working', '1 min')).toBe('Your agent · 1 min')
  })
})

describe('the agent window', () => {
  const props = (over: Partial<Parameters<typeof AgentFloat>[0]> = {}) => ({
    small: false,
    onSmall: vi.fn(),
    label: 'Your agent, doing it for you',
    title: 'Doing it for you',
    sub: 'Your agent · 2 min so far · in its own copy',
    steps: agentSteps(base),
    last: 'edited worker-compose.yaml · +3 −1',
    askFirst: false,
    acts: <button type="button">Stop</button>,
    pill: 'Fixing problem 3 of 6 · 2 min',
    onChat: vi.fn(),
    ...over,
  })

  it('floats with its steps, the one going on, what it did last, whether it asks first, and Stop', async () => {
    await mount(<AgentFloat {...props()} />)
    const w = el.querySelector('section[aria-label="Your agent, doing it for you"]') as HTMLElement
    expect(w.querySelector('.iii-cloud-float-title b')?.textContent).toBe('Doing it for you')
    expect([...w.querySelectorAll('.iii-cloud-float-step')].map((s) => s.getAttribute('data-state'))).toEqual([
      'done',
      'now',
      'next',
      'next',
      'next',
    ])
    expect(w.querySelector('[aria-current=step]')?.textContent).toContain('Fixing problem 3 of 6')
    expect(w.querySelector('.iii-cloud-float-last')?.textContent).toBe('Lastedited worker-compose.yaml · +3 −1')
    const ask = w.querySelector('input[type=checkbox]') as HTMLInputElement
    // It says what was chosen; it does not change it from here.
    expect(ask.checked).toBe(false)
    expect(ask.disabled).toBe(true)
    expect(w.querySelector('.iii-cloud-float-foot')?.textContent).toBe('Stop')
  })

  it('has no box for asking before a deploy when it never deploys, and no "Last" when there is none', async () => {
    await mount(<AgentFloat {...props({ askFirst: null, last: null })} />)
    expect(el.querySelector('input[type=checkbox]')).toBeNull()
    expect(el.querySelector('.iii-cloud-float-last')).toBeNull()
  })

  it('is made small, and is a pill that opens it again', async () => {
    const onSmall = vi.fn()
    await mount(<AgentFloat {...props({ onSmall })} />)
    await click(btn('Make it small'))
    expect(onSmall).toHaveBeenCalledWith(true)
    await mount(<AgentFloat {...props({ onSmall, small: true })} />)
    expect(el.querySelector('section')).toBeNull()
    const pill = el.querySelector('.iii-cloud-float-pill') as HTMLElement
    expect(pill.textContent).toBe('Fixing problem 3 of 6 · 2 min')
    await click(pill)
    expect(onSmall).toHaveBeenLastCalledWith(false)
  })

  it('opens the chat from its head only when there is a chat', async () => {
    const onChat = vi.fn()
    await mount(<AgentFloat {...props({ onChat })} />)
    await click(btn('Open the chat'))
    expect(onChat).toHaveBeenCalled()
    await mount(<AgentFloat {...props({ onChat: undefined })} />)
    expect(btn('Open the chat')).toBeFalsy()
  })

  it('"Your agent is on it" shows and hides the window', async () => {
    const onSmall = vi.fn()
    await mount(<OnItButton small={false} onSmall={onSmall} />)
    expect(el.querySelector('button')?.getAttribute('aria-pressed')).toBe('true')
    await click(el.querySelector('button'))
    expect(onSmall).toHaveBeenCalledWith(true)
    await mount(<OnItButton small onSmall={onSmall} />)
    expect(el.querySelector('button')?.getAttribute('aria-pressed')).toBe('false')
  })
})
