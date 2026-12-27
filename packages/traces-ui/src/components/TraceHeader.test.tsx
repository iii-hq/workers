/** The detail heading names the span alone (QA R24): the worker beside it
 *  used to sit inside the <h2>, announced as "shop::checkoutiii-node". */

import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import type { WaterfallData } from '../lib/traceTransform'
import { TraceHeader } from './TraceHeader'

const data = {
  spans: [
    {
      name: 'shop::checkout',
      span_id: 's1',
      trace_id: 't1',
      duration_ms: 120,
      status: 'ok',
      depth: 0,
      start_percent: 0,
      width_percent: 100,
      attributes: {},
      events: [],
      links: [],
      service_name: 'iii-node',
      pending: false,
    },
  ],
  span_count: 1,
  total_duration_ms: 120,
} as unknown as WaterfallData

describe('TraceHeader', () => {
  it('keeps the worker out of the heading', () => {
    const html = renderToStaticMarkup(
      <TraceHeader data={data} traceId="t1" onClose={() => {}} />,
    )
    const heading = html.match(/<h2[^>]*>(.*?)<\/h2>/)?.[1] ?? ''
    expect(heading).not.toContain('<')
    expect(heading).not.toContain('iii-node')
    expect(html).toContain('iii-node')
  })

  it('names the stat after the same self time the Waterfall tags', () => {
    const html = renderToStaticMarkup(
      <TraceHeader data={data} traceId="t1" onClose={() => {}} />,
    )
    expect(html).toContain('Most self time')
    expect(html).not.toContain('Longest span')
  })
})
