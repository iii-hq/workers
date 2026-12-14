import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { ChecklistDock } from './ChecklistDock'
import type { Checklist } from './checklist'

const list: Checklist = {
  updatedAt: 1,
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

  it('says when every step is done', () => {
    const done: Checklist = {
      updatedAt: 1,
      items: list.items.map((i) => ({ ...i, status: 'completed' as const })),
    }
    const html = renderToStaticMarkup(
      <ChecklistDock list={done} running={false} defaultOpen />,
    )
    expect(html).toContain('4 of 4')
    expect(html).toContain('All steps completed')
    expect(html).toContain('text-ok')
  })

  it('does not spin while paused', () => {
    expect(render({ running: false, defaultOpen: true })).not.toContain(
      'animate-spin',
    )
  })

  it('keeps a long label on one truncated header line', () => {
    const label = 'x'.repeat(500)
    const html = renderToStaticMarkup(
      <ChecklistDock
        list={{ updatedAt: 1, items: [{ label, status: 'in_progress' }] }}
        running
      />,
    )
    expect(html).toContain(
      `<span class="min-w-0 flex-1 truncate text-ink">${label}</span>`,
    )
  })
})
