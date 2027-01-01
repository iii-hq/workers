import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { ModelMark } from './ModelMark'

const SVG = '<svg viewBox="0 0 24 24"><path d="M0 0h24v24H0z"/></svg>'

const mark = (props: Partial<Parameters<typeof ModelMark>[0]>) =>
  renderToStaticMarkup(
    <ModelMark modelId={null} providerLabel="P" {...props} />,
  )

describe('ModelMark', () => {
  it('paints the serving provider’s logo, so an API key and a subscription differ', () => {
    const model = {
      modelId: 'x::claude-opus-5-5',
      modelLabel: 'Claude Opus 5.5',
    }
    expect(mark({ ...model, providerId: 'anthropic' })).toContain(
      'data-logo="anthropic"',
    )
    expect(mark({ ...model, providerId: 'claude-code' })).toContain(
      'data-logo="claude"',
    )
  })

  it('shows the console’s logo for a provider it knows, whatever its worker declared', () => {
    expect(
      mark({ providerId: 'openai-codex', providerIconSvg: SVG }),
    ).toContain('data-logo="openai"')
    expect(mark({ providerId: 'mine', providerIconSvg: SVG })).toContain(
      'data-logo="own"',
    )
  })

  it('takes the family’s logo when the provider has none', () => {
    expect(mark({ modelLabel: 'claude-opus-5-5' })).toContain(
      'data-logo="claude"',
    )
    expect(mark({ modelLabel: 'gpt-6-astra' })).toContain('data-logo="openai"')
    expect(mark({ modelLabel: 'other' })).toContain('data-logo="initial"')
  })
})
