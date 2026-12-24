import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ProviderListEntry } from '@/lib/models-catalog'
import type { ModelOption } from '@/types/chat'
import { effortOptionsFor, ModelPicker, ModelPickerPanel } from './ModelPicker'

const MARK =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M0 0h24v24H0z"/></svg>'

const PROVIDERS: ProviderListEntry[] = [
  {
    id: 'anthropic',
    display_name: 'Anthropic',
    supports_model_listing: true,
    credential_env_var: 'ANTHROPIC_API_KEY',
    configured: true,
    available: true,
    icon_svg: MARK,
  },
  {
    id: 'openai',
    display_name: 'OpenAI',
    supports_model_listing: true,
    credential_env_var: 'OPENAI_API_KEY',
    configured: true,
    available: true,
  },
]

const OPTIONS: ModelOption[] = [
  { id: 'anthropic::claude-opus-4-7', label: 'claude opus 4.7' },
  {
    id: 'openai::gpt-5',
    label: 'gpt-5',
    supportsThinking: true,
    reasoningEfforts: [
      { effort: 'low', description: 'quick' },
      { effort: 'medium', description: 'balanced' },
      { effort: 'high', description: 'deep' },
    ],
  },
  { id: 'openai::gpt-4.1', label: 'gpt-4.1' },
]

function render(ui: React.ReactElement): string {
  return renderToStaticMarkup(<TooltipProvider>{ui}</TooltipProvider>)
}

describe('ModelPickerPanel', () => {
  it('heads each provider group with its mark and name, then the add affordance', () => {
    const html = render(
      <ModelPickerPanel
        value="openai::gpt-5"
        options={OPTIONS}
        providers={PROVIDERS}
        thinkingLevel="medium"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
        onAddProvider={() => {}}
      />,
    )
    expect(html).toContain('aria-label="Anthropic"')
    expect(html).toContain('aria-label="OpenAI"')
    expect(html).toContain('aria-label="Add a provider"')
    // The declared mark paints as a mask; the provider without one gets its initial.
    expect(html).toContain('data-provider-icon="mark"')
    expect(html).toContain('--provider-icon-mask:url(&quot;data:image/svg+xml')
    expect(html).toMatch(/data-provider-icon="initial"[^>]*>O</)
    expect(html).toContain('data-provider-group="anthropic"')
    expect(html).toContain('data-provider-group="openai"')
  })

  it('marks the selection with the stronger wash, not a ring; keyboard focus gets the house ring', () => {
    const html = render(
      <ModelPickerPanel
        value="openai::gpt-5"
        options={OPTIONS}
        providers={PROVIDERS}
        thinkingLevel="medium"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
      />,
    )
    const rows = html.match(/<button[^>]*data-model-option=[^>]*>/g) ?? []
    expect(rows).toHaveLength(3)
    for (const row of rows) {
      const selected = row.includes('aria-pressed="true"')
      // The selected row keeps its wash under the pointer; every other row
      // takes the lighter hover wash. Neither draws a ring.
      expect(row).toContain(
        selected ? 'hover:bg-surface-active' : 'hover:bg-surface-hover',
      )
      expect(row.includes('bg-surface-selected')).toBe(selected)
      expect(row).not.toContain('ring-rule-focus')
      expect(row).toContain('focus-visible:ring-2')
    }
  })

  it('shows the effort slider for the selected model and a quiet note otherwise', () => {
    const withLevels = render(
      <ModelPickerPanel
        value="openai::gpt-5"
        options={OPTIONS}
        providers={PROVIDERS}
        thinkingLevel="high"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
      />,
    )
    expect(withLevels).toContain('type="range"')
    expect(withLevels).toContain('aria-valuetext="high"')
    // default + low + medium + high → high sits at the end of the ramp.
    expect(withLevels).toContain('--effort-ratio:1')

    const fixed = render(
      <ModelPickerPanel
        value="openai::gpt-4.1"
        options={OPTIONS}
        providers={PROVIDERS}
        thinkingLevel="default"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
      />,
    )
    expect(fixed).not.toContain('type="range"')
    expect(fixed).toContain('Fixed for this model')

    const hidden = render(
      <ModelPickerPanel
        value="openai::gpt-5"
        options={OPTIONS}
        providers={PROVIDERS}
        thinkingLevel="high"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
        showReasoningEffort={false}
      />,
    )
    expect(hidden).not.toContain('Reasoning effort')
  })

  it('invites adding a provider when the catalog is empty', () => {
    const html = render(
      <ModelPickerPanel
        value={null}
        options={[]}
        providers={[]}
        thinkingLevel="default"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
        onAddProvider={() => {}}
      />,
    )
    expect(html).toContain('Add one from the registry')
    expect(html).toContain('aria-label="Add a provider"')
    expect(html).toContain('Choose a model to adjust')
  })

  it('without the prop the list and trigger are unchanged', () => {
    const panel = render(
      <ModelPickerPanel
        value={null}
        options={OPTIONS}
        providers={PROVIDERS}
        thinkingLevel="default"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
      />,
    )
    const rows = panel.match(/<button[^>]*data-model-option=[^>]*>/g) ?? []
    expect(rows).toHaveLength(3)
    expect(panel).not.toContain('Automatic')
    const trigger = (options: ModelOption[], loading?: boolean) =>
      render(
        <ModelPicker
          value={null}
          options={options}
          providers={PROVIDERS}
          thinkingLevel="default"
          onChange={() => {}}
          onThinkingLevelChange={() => {}}
          loading={loading}
          placeholder="Chat default"
        />,
      )
    expect(trigger([])).toContain('No models')
    expect(trigger(OPTIONS)).toContain('Chat default')
    expect(trigger([], true)).toContain('Loading…')
  })
})

describe('ModelPicker automatic choice', () => {
  const automatic = { label: 'Automatic · no usable model', onSelect: () => {} }

  it('the trigger names the automatic choice with an empty catalog', () => {
    for (const loading of [false, true]) {
      const html = render(
        <ModelPicker
          value={null}
          options={[]}
          providers={[]}
          thinkingLevel="default"
          onChange={() => {}}
          onThinkingLevelChange={() => {}}
          loading={loading}
          automatic={automatic}
        />,
      )
      expect(html).toContain('Automatic · no usable model')
      expect(html).not.toContain('No models')
      expect(html).not.toContain('Loading…')
    }
    // A stored model wins over the automatic label.
    const pinned = render(
      <ModelPicker
        value="openai::gpt-5"
        options={OPTIONS}
        providers={PROVIDERS}
        thinkingLevel="default"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
        automatic={automatic}
      />,
    )
    expect(pinned).not.toContain('Automatic')
  })

  it('leads the panel list, selected only while no model is stored', () => {
    const panel = (value: string | null) =>
      render(
        <ModelPickerPanel
          value={value}
          options={OPTIONS}
          providers={PROVIDERS}
          thinkingLevel="default"
          onChange={() => {}}
          onThinkingLevelChange={() => {}}
          automatic={{ label: 'Automatic · gpt-5', onSelect: () => {} }}
        />,
      )
    const rows = (html: string) =>
      html.match(/<button[^>]*data-model-option=[^>]*>/g) ?? []
    const unset = rows(panel(null))
    expect(unset).toHaveLength(4)
    expect(unset[0]).toContain('data-model-option=":automatic"')
    expect(unset[0]).toContain('aria-pressed="true"')
    // The sheet does not trap Tab the way the menu does, so a tabbed-to row needs the ring.
    expect(unset[0]).toContain('focus-visible:ring-2')
    const pinned = rows(panel('openai::gpt-5'))
    expect(pinned[0]).toContain('aria-pressed="false"')
  })
})

describe('Speed', () => {
  const FAST_OPTIONS: ModelOption[] = [
    {
      id: 'anthropic::claude-opus-5-5',
      label: 'claude opus 5.5',
      speeds: [
        {
          speed: 'fast',
          description: 'Up to 2.5x faster output at 2x the token price',
        },
      ],
    },
    { id: 'anthropic::claude-sonnet-5-5', label: 'claude sonnet 5.5' },
  ]

  const panel = (
    value: string,
    speed: string,
    onSpeedChange: ((next: string) => void) | null = () => {},
  ) =>
    render(
      <ModelPickerPanel
        value={value}
        options={FAST_OPTIONS}
        providers={PROVIDERS}
        thinkingLevel="default"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
        speed={speed}
        onSpeedChange={onSpeedChange ?? undefined}
      />,
    )

  it('shows one Fast row with its chord and a switch for a model that offers fast', () => {
    const html = panel('anthropic::claude-opus-5-5', 'standard')
    expect(html).toContain('data-speed-control')
    expect(html).toMatch(/<label[^>]*>Fast<\/label>/)
    expect(html).toContain('data-speed-shortcut')
    expect(html).toContain('data-slot="switch"')
    // What Fast trades rides as the row's description.
    expect(html).toContain(
      'Prioritizes response speed. Up to 2.5x faster output at 2x the token price.',
    )
    expect(html).not.toContain('Standard')
    expect(html).toMatch(
      /role="switch"[^>]*aria-checked="false"|aria-checked="false"[^>]*role="switch"/,
    )
    expect(panel('anthropic::claude-opus-5-5', 'fast')).toMatch(
      /role="switch"[^>]*aria-checked="true"|aria-checked="true"[^>]*role="switch"/,
    )
  })

  it('hides the switch for a model without tiers and for pickers that configure no sends', () => {
    expect(panel('anthropic::claude-sonnet-5-5', 'fast')).not.toContain(
      'data-speed-control',
    )
    expect(panel('anthropic::claude-opus-5-5', 'fast', null)).not.toContain(
      'data-speed-control',
    )
  })

  it('names Fast on the trigger only when the model runs it', () => {
    const trigger = (value: string, speed: string) =>
      render(
        <ModelPicker
          value={value}
          options={FAST_OPTIONS}
          providers={PROVIDERS}
          thinkingLevel="default"
          onChange={() => {}}
          onThinkingLevelChange={() => {}}
          speed={speed}
          onSpeedChange={() => {}}
        />,
      )
    const fast = trigger('anthropic::claude-opus-5-5', 'fast')
    expect(fast).toContain('data-speed-label')
    expect(fast).toContain('speed: fast')
    expect(trigger('anthropic::claude-opus-5-5', 'standard')).not.toContain(
      'data-speed-label',
    )
    // A chat still set to Fast on a model without the tier runs standard.
    expect(trigger('anthropic::claude-sonnet-5-5', 'fast')).not.toContain(
      'data-speed-label',
    )
  })
})

describe('effortOptionsFor', () => {
  const model: ModelOption = {
    id: 'p::m',
    label: 'm',
    supportsThinking: true,
    supportsThinkingOff: false,
  }

  it('says which level Default stands for where the catalog knows it', () => {
    const [first, ...levels] = effortOptionsFor({
      ...model,
      reasoningEfforts: [
        { effort: 'low' },
        { effort: 'medium', default: true },
      ],
    })
    expect(first).toMatchObject({
      effort: 'default',
      label: 'default (medium)',
    })
    expect(levels.map((option) => option.effort)).toEqual(['low', 'medium'])
  })

  it('leaves Default plain where it does not', () => {
    for (const reasoningEfforts of [undefined, [{ effort: 'low' }]]) {
      const [first] = effortOptionsFor({ ...model, reasoningEfforts })
      expect(first.effort).toBe('default')
      expect(first.label).toBeUndefined()
    }
  })
})

describe('inEffortOrder', () => {
  it('puts a provider’s levels least to most, whatever order it listed them in', async () => {
    const { inEffortOrder } = await import('./ModelPicker')
    expect(
      inEffortOrder([
        { effort: 'max' },
        { effort: 'high' },
        { effort: 'low' },
      ]).map((option) => option.effort),
    ).toEqual(['low', 'high', 'max'])
    // A level it does not know keeps its place after the known ones.
    expect(
      inEffortOrder([{ effort: 'turbo' }, { effort: 'medium' }]).map(
        (option) => option.effort,
      ),
    ).toEqual(['medium', 'turbo'])
  })
})

describe('ModelPicker trigger identity', () => {
  it('marks the provider’s connection on the trigger and spells it in the title', () => {
    const html = render(
      <ModelPicker
        value="openai::gpt-5"
        options={OPTIONS}
        providers={PROVIDERS}
        thinkingLevel="default"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
        showRefresh={false}
      />,
    )
    expect(html).toContain('data-connection-kind="api"')
    expect(html).toContain('title="GPT-5 · OpenAI · API key"')
  })

  it('keeps naming a model whose provider is missing instead of asking for one', () => {
    const html = render(
      <ModelPicker
        value="openai-codex::gpt-5.5"
        options={OPTIONS}
        providers={PROVIDERS}
        thinkingLevel="default"
        onChange={() => {}}
        onThinkingLevelChange={() => {}}
        showRefresh={false}
      />,
    )
    expect(html).toContain('GPT-5.5')
    expect(html).toContain('data-model-unavailable')
    expect(html).toContain('data-connection-kind="subscription"')
    expect(html).not.toContain('Choose model')
  })
})
