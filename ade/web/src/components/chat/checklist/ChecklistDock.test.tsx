// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { saveScreenReaderLevel } from '@/lib/screen-reader-level'
import {
  ChecklistDock,
  ChecklistGroups,
  ChecklistStatus,
} from './ChecklistDock'
import {
  type Checklist,
  type ChecklistState,
  checklistProgress,
} from './checklist'

const list: Checklist = {
  items: [
    { label: 'Redraw the grids', status: 'completed', group: 'Rework' },
    {
      label: 'Extend the sheet',
      status: 'in_progress',
      group: 'Rework',
      detail: 'Both scales side by side',
    },
    {
      label: 'Regenerate assets',
      status: 'pending',
      group: 'Rework',
      detail: 'Hidden detail',
    },
    { label: 'Run the build', status: 'pending', group: 'Verify' },
  ],
}

const render = (props: Partial<Parameters<typeof ChecklistDock>[0]> = {}) =>
  renderToStaticMarkup(<ChecklistDock list={list} running {...props} />)

describe('ChecklistDock', () => {
  it('starts collapsed on the count and the current step', () => {
    const html = render()
    expect(html).toContain('aria-label="checklist"')
    expect(html).toContain('aria-expanded="false"')
    expect(html).toContain('1 of 4')
    expect(html).toContain('Extend the sheet')
    expect(html).not.toContain('Redraw the grids')
    expect(html).toContain('animate-spin')
  })

  it('opens on the groups, their counts and the detail of the current step', () => {
    const html = render({ defaultOpen: true })
    expect(html).toContain('aria-expanded="true"')
    expect(html).toContain('Rework')
    expect(html).toContain('1/3')
    expect(html).toContain('Verify')
    expect(html).toContain('0/1')
    expect(html).toContain('Both scales side by side')
    expect(html).not.toContain('Hidden detail')
    expect(html).toContain('>Completed<')
    expect(html).toContain('>In progress<')
    expect(html).toContain('>Pending<')
    expect(html).toContain('bg-surface-selected')
  })

  it('does not spin while paused', () => {
    const html = render({ running: false, defaultOpen: true })
    expect(html).not.toContain('animate-spin')
    expect(html).toContain('data-iii-icon="circle-pause"')
  })

  it('shows every step detail when asked, for a finished list', () => {
    const html = renderToStaticMarkup(
      <ChecklistGroups
        groups={checklistProgress(list).groups}
        running={false}
        allDetails
      />,
    )
    expect(html).toContain('Both scales side by side')
    expect(html).toContain('Hidden detail')
    expect(html).toContain('1/3')
  })

  it('keeps a long label on one truncated header line', () => {
    const label = 'x'.repeat(500)
    const html = renderToStaticMarkup(
      <ChecklistDock
        list={{ items: [{ label, status: 'in_progress' }] }}
        running
      />,
    )
    expect(html).toContain(
      `<span class="min-w-0 flex-1 truncate text-ink">${label}</span>`,
    )
  })
})

describe('ChecklistStatus', () => {
  const done = (finishedAt: number) => ({
    items: [{ label: 'Ship it', status: 'completed' as const }],
    finishedAt,
  })

  /** The status text after each state in turn, in one mounted region. */
  async function said(...states: ChecklistState[]) {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
    const host = document.body.appendChild(document.createElement('div'))
    const root = createRoot(host)
    const texts: string[] = []
    for (const lists of states) {
      await act(async () => root.render(<ChecklistStatus lists={lists} />))
      texts.push(host.querySelector('[role="status"]')?.textContent ?? '')
    }
    await act(async () => root.unmount())
    host.remove()
    vi.unstubAllGlobals()
    return texts
  }

  beforeEach(() => saveScreenReaderLevel('everything'))
  afterEach(() => localStorage.clear())

  it('is steps: silent unless each step is read', async () => {
    saveScreenReaderLevel('messages')
    expect(
      await said(
        { list, finished: [done(1)] },
        { list: null, finished: [done(2), done(1)] },
      ),
    ).toEqual(['', ''])
  })

  it('says where the list stands, then that it is done', async () => {
    expect(
      await said(
        { list: null, finished: [] },
        { list, finished: [done(1)] },
        { list: null, finished: [done(2), done(1)] },
      ),
    ).toEqual([
      '',
      'Checklist: 1 of 4 completed. Extend the sheet',
      'Checklist completed',
    ])
  })

  it('stays silent for a chat opened on lists already done', async () => {
    expect(
      await said(
        { list: null, finished: [] },
        { list: null, finished: [done(1)] },
      ),
    ).toEqual(['', ''])
  })

  it('stays silent when a read comes back without the finished lists', async () => {
    expect(
      await said({ list, finished: [done(1)] }, { list: null, finished: [] }),
    ).toEqual(['Checklist: 1 of 4 completed. Extend the sheet', ''])
  })

  it('stays silent when the list is cleared without being done', async () => {
    expect(
      await said(
        { list, finished: [done(1)] },
        { list: null, finished: [done(1)] },
      ),
    ).toEqual(['Checklist: 1 of 4 completed. Extend the sheet', ''])
  })
})
