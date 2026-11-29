import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import {
  EdgeAddZone,
  PanelDragHandle,
  ResizeHandle,
  SplitPreview,
} from './pane-controls'

describe('PanelDragHandle', () => {
  it('is desktop-only and exposes pointer and keyboard reorder controls', () => {
    const markup = renderToStaticMarkup(
      <PanelDragHandle
        index={1}
        count={3}
        onDragStart={vi.fn()}
        onDragEnd={vi.fn()}
        onMove={vi.fn()}
      />,
    )

    expect(markup).toContain('aria-label="reorder panel 2"')
    expect(markup).toContain(
      'aria-keyshortcuts="ArrowLeft ArrowRight Home End"',
    )
    expect(markup).toContain('draggable="true"')
    expect(markup).toContain('hidden')
    expect(markup).toContain('sm:flex')
  })
})

describe('EdgeAddZone', () => {
  it('keeps an idle hover target that spans the gutter and the panel edge', () => {
    const markup = renderToStaticMarkup(
      <EdgeAddZone side="right" onAdd={vi.fn()} />,
    )

    expect(markup).toContain('w-1.5 sm:w-2')
    expect(markup).toContain('show Split right control')
  })

  it('always marks a discovered edge with a slim handle, asleep until a mouse is near', () => {
    const markup = renderToStaticMarkup(
      <EdgeAddZone side="right" onAdd={vi.fn()} />,
    )

    // The handle is always drawn, so the edge is never invisible: the full
    // 20×48px `+` tab, tucked 12px into the wall (Motion slides it out with
    // a transform + clip-path, never width/height) until a mouse is near.
    expect(markup).toContain('h-12 w-5')
    expect(markup).toContain('border border-edge')
    expect(markup).toContain('translateX(12px)')
    expect(markup).toContain('inset(0px 12px 0px 0px)')
    // …it rests tucked and still: no shake.
    expect(markup).not.toContain('data-awake')
    expect(markup).not.toContain('data-nudge')
    expect(markup).toContain('lucide-plus')
    expect(markup).toContain('rounded-l-sm border-r-0')
    // Focus wakes it too, in accent.
    expect(markup).toContain('group-focus-visible/edge:border-accent')
  })

  it('keeps the tab out and shaking only while discovery is active', () => {
    const markup = renderToStaticMarkup(
      <EdgeAddZone side="right" nudge onAdd={vi.fn()} />,
    )

    expect(markup).toContain('data-awake=""')
    expect(markup).toContain('data-nudge=""')
    expect(markup).toContain('inset(0px 0px 0px 0px)')
    expect(markup).toContain('aria-hidden="true"')
  })

  it('keeps the first-run tab visible while temporarily disabling interaction', () => {
    const markup = renderToStaticMarkup(
      <EdgeAddZone side="left" nudge disabled onAdd={vi.fn()} />,
    )

    expect(markup).toContain('data-awake=""')
    expect(markup).toContain('rounded-r-sm border-l-0')
    expect(markup).toContain('disabled=""')
    expect(markup).toMatch(/^<div class="[^"]*pointer-events-none/)
  })

  it('disables a discovered edge but keeps its resting handle', () => {
    const markup = renderToStaticMarkup(
      <EdgeAddZone side="left" disabled onAdd={vi.fn()} />,
    )

    expect(markup).not.toContain('data-awake')
    expect(markup).toContain('border border-edge')
    expect(markup).toContain('disabled=""')
    expect(markup).toMatch(/^<div class="[^"]*pointer-events-none/)
  })
})

describe('SplitPreview', () => {
  it('is a floating pane-shaped card, not a dashed outline', () => {
    const markup = renderToStaticMarkup(
      <SplitPreview side="right" columns={1} onAdd={vi.fn()} />,
    )

    expect(markup).toContain('aria-label="Split right"')
    expect(markup).toContain('bg-panel-raised')
    expect(markup).toContain('shadow-floating')
    expect(markup).toContain('font-inter')
    expect(markup).toContain('data-side="right"')
    expect(markup).not.toContain('border-dashed')
    expect(markup).not.toContain('backdrop-blur')
    expect(markup).not.toContain('hover:border-accent')
  })

  it('draws the columns the tab will have, the new one solid on its side', () => {
    const right = renderToStaticMarkup(
      <SplitPreview side="right" columns={2} onAdd={vi.fn()} />,
    )
    expect(right.match(/bg-ink\/20/g)).toHaveLength(2)
    expect(right.match(/shrink-0 bg-ink"/g)).toHaveLength(1)
    // The solid column is the last rectangle on the right edge…
    expect(right.indexOf('bg-ink/20')).toBeLessThan(
      right.indexOf('shrink-0 bg-ink"'),
    )

    const left = renderToStaticMarkup(
      <SplitPreview side="left" columns={1} onAdd={vi.fn()} />,
    )
    expect(left.match(/bg-ink\/20/g)).toHaveLength(1)
    // …and the first one on the left edge.
    expect(left.indexOf('shrink-0 bg-ink"')).toBeLessThan(
      left.indexOf('bg-ink/20'),
    )
  })

  it('caps the schematic so a wide tab still fits the card', () => {
    const markup = renderToStaticMarkup(
      <SplitPreview side="right" columns={12} onAdd={vi.fn()} />,
    )

    expect(markup.match(/bg-ink\/20/g)).toHaveLength(3)
  })

  it('teaches each edge its own key: the bracket on its side', () => {
    const right = renderToStaticMarkup(
      <SplitPreview side="right" columns={1} onAdd={vi.fn()} />,
    )
    expect(right).toContain('<kbd')
    expect(right).toContain('title="Split right (alt ])"')

    const left = renderToStaticMarkup(
      <SplitPreview side="left" columns={1} onAdd={vi.fn()} />,
    )
    expect(left).toContain('<kbd')
    expect(left).toContain('title="Split left (alt [)"')
  })

  it('mentions the other edge only during discovery', () => {
    const nudged = renderToStaticMarkup(
      <SplitPreview side="right" columns={1} nudge onAdd={vi.fn()} />,
    )
    expect(nudged).toContain('The left edge works too.')

    const settled = renderToStaticMarkup(
      <SplitPreview side="right" columns={1} onAdd={vi.fn()} />,
    )
    expect(settled).not.toContain('edge works too')
  })

  it('grows out of its edge: scaled from that side, a short slide in', () => {
    const left = renderToStaticMarkup(
      <SplitPreview side="left" columns={1} onAdd={vi.fn()} />,
    )
    const right = renderToStaticMarkup(
      <SplitPreview side="right" columns={1} onAdd={vi.fn()} />,
    )

    expect(left).toContain('transform-origin:left center')
    expect(left).toContain('translateX(-8px) scale(0.96)')
    expect(right).toContain('transform-origin:right center')
    expect(right).toContain('translateX(8px) scale(0.96)')
  })
})

describe('ResizeHandle', () => {
  it('leaves the focus order while its panel boundary collapses', () => {
    const markup = renderToStaticMarkup(
      <ResizeHandle
        value={50}
        motionState="exiting"
        onResize={vi.fn()}
        onCommit={vi.fn()}
        containerWidth={() => 1000}
      />,
    )

    expect(markup).toContain('workspace-panel-divider-exit')
    expect(markup).toContain('aria-hidden="true"')
    expect(markup).toContain('tabindex="-1"')
  })

  it('disables resize without hiding an idle boundary', () => {
    const markup = renderToStaticMarkup(
      <ResizeHandle
        value={50}
        disabled
        onResize={vi.fn()}
        onCommit={vi.fn()}
        containerWidth={() => 1000}
      />,
    )

    expect(markup).toContain('aria-disabled="true"')
    expect(markup).toContain('tabindex="-1"')
    expect(markup).toContain('pointer-events-none')
    expect(markup).not.toContain('aria-hidden')
  })
})
