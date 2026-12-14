import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { ChecklistDock, ChecklistGroups } from './ChecklistDock'
import { type Checklist, checklistProgress } from './checklist'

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
    expect(html).toContain('lucide-circle-pause')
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
