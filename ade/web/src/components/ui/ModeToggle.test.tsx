import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { SegmentedControl } from './ModeToggle'

describe('SegmentedControl', () => {
  it('uses shared line tabs and semantic icons by default', () => {
    const html = renderToStaticMarkup(
      <SegmentedControl
        value="data"
        onChange={() => undefined}
        options={[
          { value: 'data', label: 'Data' },
          { value: 'sql', label: 'SQL' },
        ]}
        aria-label="Database panel"
      />,
    )

    // The shadcn toggle group: one pressed item, arrow keys move.
    expect(html).toContain('data-slot="toggle-group"')
    expect(html).toContain('data-variant="tabs"')
    expect(html).toContain('iii-ui-tab__icon')
    expect(html).toContain('iii-ui-icon')
    expect(html).toContain('aria-pressed="true"')
  })

  it('keeps persistent choices segmented and icon-free', () => {
    const html = renderToStaticMarkup(
      <SegmentedControl
        value="dark"
        onChange={() => undefined}
        variant="radio"
        options={[
          { value: 'light', label: 'Light' },
          { value: 'dark', label: 'Dark' },
        ]}
        aria-label="Theme"
      />,
    )

    expect(html).toContain('data-variant="radio"')
    expect(html).toContain('data-spacing="0"')
    expect(html).not.toContain('iii-ui-tab__icon')
  })

  it('shows a radio icon only when the option passes one', () => {
    const html = renderToStaticMarkup(
      <SegmentedControl
        value="package"
        onChange={() => undefined}
        variant="radio"
        options={[
          { value: 'package', label: 'Package', icon: <svg data-icon="" /> },
          { value: 'path', label: 'Path' },
        ]}
        aria-label="Source"
      />,
    )

    expect(html.match(/iii-ui-tab__icon/g)).toHaveLength(1)
    expect(html).toContain('data-icon')
  })

  it('renders icon-only tabs with accessible labels and tooltip triggers', () => {
    const html = renderToStaticMarkup(
      <TooltipProvider delay={0}>
        <SegmentedControl
          value="skills"
          onChange={() => undefined}
          iconOnly
          options={[
            { value: 'skills', label: 'Skills' },
            { value: 'agents', label: 'Agent Profiles' },
          ]}
          aria-label="Directory collection"
        />
      </TooltipProvider>,
    )

    expect(html).toContain('data-icon-only="true"')
    expect(html).toContain('aria-label="Skills"')
    expect(html).toContain('aria-label="Agent Profiles"')
    expect(html).toContain('data-slot="tooltip-trigger"')
    expect(html).not.toContain('<span>Skills</span>')
  })
})
