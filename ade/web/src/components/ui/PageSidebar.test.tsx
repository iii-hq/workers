import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { PageSidebar } from './PageSidebar'

function renderSidebar(sidebar: React.ReactNode): string {
  return renderToStaticMarkup(
    <TooltipProvider delay={0}>{sidebar}</TooltipProvider>,
  )
}

describe('PageSidebar', () => {
  it('preserves the fixed-width primitive for existing consumers', () => {
    const html = renderSidebar(
      <PageSidebar width={312} className="catalog-navigation">
        navigation
      </PageSidebar>,
    )

    expect(html).toContain('style="width:312px"')
    expect(html).toContain('catalog-navigation')
    expect(html).toContain('>navigation</aside>')
    expect(html).not.toContain('aria-expanded')
  })

  it('renders one stable managed aside with accessible controls', () => {
    const html = renderSidebar(
      <PageSidebar
        label="projects"
        defaultWidth={240}
        minWidth={180}
        maxWidth={360}
        collapsible
        resizable
        header={<button type="button">new project</button>}
        collapsedActions={<button type="button">new</button>}
      >
        <input aria-label="filter projects" />
      </PageSidebar>,
    )

    expect(html.match(/<aside/g)).toHaveLength(1)
    expect(html).toContain('aria-label="projects"')
    expect(html).toContain('style="width:240px"')
    expect(html).toContain('aria-label="collapse projects"')
    expect(html).toContain('aria-expanded="true"')
    expect(html).toContain('aria-label="resize projects"')
    expect(html).toContain('aria-valuemin="180"')
    expect(html).toContain('aria-valuemax="360"')
  })

  it('leads the top row with the toggle on the outer edge when asked', () => {
    const inner = renderSidebar(
      <PageSidebar label="projects" collapsible>
        navigation
      </PageSidebar>,
    )
    const outer = renderSidebar(
      <PageSidebar label="projects" collapsible togglePlacement="outer">
        navigation
      </PageSidebar>,
    )

    /* Default: the toggle hugs the edge against the main column and the
       header row keeps room for it on the right. */
    expect(inner).toMatch(/right-1"[^>]*aria-label="collapse projects"/)
    expect(inner).toContain('pr-11')
    /* Outer: the toggle hugs the pane's edge and the row clears it on the left. */
    expect(outer).toMatch(/left-1"[^>]*aria-label="collapse projects"/)
    expect(outer).toContain('pl-11')
    expect(outer).not.toContain('pr-11')
  })

  it('keeps expanded content mounted and inert while collapsed', () => {
    const html = renderSidebar(
      <PageSidebar label="sessions" collapsible defaultCollapsed>
        <button type="button">session one</button>
      </PageSidebar>,
    )

    expect(html).toContain('data-collapsed=""')
    expect(html).toContain('style="width:36px"')
    expect(html).toContain('aria-label="expand sessions"')
    expect(html).toContain('aria-expanded="false"')
    expect(html).toContain('session one')
    expect(html).toContain('inert=""')
  })

  it('makes narrow navigation full-width without changing the wide preference', () => {
    const html = renderSidebar(
      <PageSidebar label="files" collapsible defaultCollapsed narrow>
        file tree
      </PageSidebar>,
    )

    expect(html).toContain('style="width:100%"')
    expect(html).toContain('data-narrow=""')
    expect(html).toContain('file tree')
    expect(html).not.toContain('data-drawer')
    expect(html).not.toContain('data-collapsed')
    expect(html).not.toContain('aria-label="expand files"')
    expect(html).not.toContain('aria-label="close files"')
  })

  it('keeps the drawer presentation as an explicit narrow mode', () => {
    const html = renderSidebar(
      <PageSidebar label="files" narrow narrowMode="drawer">
        file tree
      </PageSidebar>,
    )

    expect(html).toContain('style="width:36px"')
    expect(html).toContain('data-narrow=""')
    expect(html).toContain('data-drawer="closed"')
    expect(html).toContain('data-collapsed=""')
    expect(html).toContain('file tree')
    expect(html).toContain('aria-label="expand files"')
    expect(html).not.toContain('aria-label="close files"')
  })
})
