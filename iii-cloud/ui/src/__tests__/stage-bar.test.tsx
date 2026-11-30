// StageBar: parts to one scale, the running part's fill, and where the scale ends.
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { barScale, StageBar } from '../StageBar'

describe('StageBar', () => {
  it('draws each part to the scale, and the running one filled to what it spent', () => {
    const html = renderToStaticMarkup(
      <StageBar
        label="#6"
        scaleMs={220_000}
        parts={[
          { key: 'plan', ms: 3_000, state: 'done' },
          { key: 'build', ms: 130_000, state: 'run', fill: 0.5 },
          { key: 'workers', ms: 44_000, state: 'next' },
        ]}
      />,
    )
    expect(html).toContain('width:1.36%')
    expect(html).toContain('width:59.09%')
    expect(html).toContain('data-state="run"')
    expect(html).toContain('width:50%')
    expect(html).toContain('aria-label="#6"')
  })

  it('ends the scale past the longest bar, on a 20 s step', () => {
    expect(barScale([194_000, 192_000, 170_000])).toBe(200_000)
    expect(barScale([200_000])).toBe(220_000)
    expect(barScale([])).toBe(20_000)
  })
})

describe('barPartsOfCloud', () => {
  it('draws a canceled deployment with what it ran and nothing to come', async () => {
    const { barPartsOfCloud } = await import('../model')
    const t = (s: number) => new Date(Date.UTC(2026, 10, 28, 14, 0, s)).toISOString()
    const parts = barPartsOfCloud(
      {
        id: 'd4',
        number: 4,
        environment_id: 'e',
        type: 'push',
        status: 'canceled',
        current: false,
        commit: { sha: 'abc' },
        triggered_by: { user_id: null, api_key_id: null },
        created_at: t(0),
        finished_at: t(40),
        stages: [
          { name: 'validation', status: 'passed', started_at: t(0), finished_at: t(3) },
          { name: 'build', status: 'canceled', started_at: t(3), finished_at: t(40) },
          { name: 'workers', status: 'pending', started_at: null, finished_at: null },
        ],
      },
      {},
      Date.parse(t(60)),
    )
    expect(parts.some((p) => p.state === 'run' || p.state === 'next')).toBe(false)
  })
})
