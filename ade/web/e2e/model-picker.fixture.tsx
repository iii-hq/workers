import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { ComposerEffortColumn } from '../src/components/chat/model-picker/ComposerEffortColumn'
import { ComposerPickerFooter } from '../src/components/chat/model-picker/ComposerPickerFooter'
import { describeComposerEffort } from '../src/components/chat/model-picker/describeComposerEffort'
import { providerInstanceEntry } from '../src/components/chat/model-picker/lib/instances'
import type { ModelPick } from '../src/components/chat/model-picker/lib/picker-props'
import type {
  ProviderOptionDescriptor,
  ProviderOptionSelection,
} from '../src/components/chat/model-picker/lib/types'
import { ProviderModelPicker } from '../src/components/chat/model-picker/ProviderModelPicker'
import type { ModelEsque } from '../src/components/chat/model-picker/providerIconUtils'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import { BUILT_IN_HARNESS } from '../src/lib/harnesses'
import {
  PickerLookContext,
  parsePickerLook,
} from '../src/lib/model-picker-look'
import { ConsolePicker } from './console-picker.fixture'
import '../src/index.css'

const query = new URLSearchParams(window.location.search)
const plain = query.has('plain')
/** How many models iii offers. */
const offered = Number(query.get('many') ?? 24)

const effort = (...ids: string[]): ProviderOptionDescriptor => ({
  id: 'effort',
  label: 'Reasoning',
  type: 'select',
  role: 'reasoning',
  options: ids.map((id) => ({
    id,
    label: id === 'xhigh' ? 'Extra High' : id[0].toUpperCase() + id.slice(1),
    ...(id === 'medium' ? { isDefault: true } : {}),
  })),
})
const FAST: ProviderOptionDescriptor = {
  id: 'fastMode',
  label: 'Fast Mode',
  type: 'boolean',
}
const CLAUDE: ProviderOptionDescriptor[] = [
  effort('low', 'medium', 'high', 'xhigh', 'max'),
  {
    id: 'contextWindow',
    label: 'Context window',
    type: 'select',
    options: [
      { id: '200k', label: '200k', isDefault: true },
      { id: '1m', label: '1M' },
    ],
  },
  { id: 'thinking', label: 'Show thinking', type: 'boolean' },
  { id: 'ultracode', label: 'Ultracode', type: 'boolean' },
  FAST,
]
const model = (
  slug: string,
  name: string,
  optionDescriptors: ProviderOptionDescriptor[] = [],
  over: Partial<ModelEsque> = {},
): ModelEsque => ({ slug, name, capabilities: { optionDescriptors }, ...over })

const levels = [effort('low', 'medium', 'high', 'xhigh')]
const HARNESSES = [
  providerInstanceEntry(
    BUILT_IN_HARNESS,
    {
      state: 'ready',
      models: Array.from({ length: offered }, (_, n) =>
        model(
          `acme::model-${n + 1}`,
          `Acme model ${n + 1}`,
          n % 3 === 2 ? [] : [...levels, FAST],
          n > offered - 5 ? { isLegacy: true } : {},
        ),
      ),
    },
    'iii',
  ),
  providerInstanceEntry(
    { ...BUILT_IN_HARNESS, id: 'acp-codex', name: 'Codex' },
    {
      state: 'ready',
      models: ['Astra', 'Sol', 'Luna'].map((name) =>
        model(`codex::${name.toLowerCase()}`, `GPT-6 ${name}`, levels),
      ),
    },
    'iii',
  ),
  providerInstanceEntry(
    { ...BUILT_IN_HARNESS, id: 'claude-code', name: 'Claude Code' },
    {
      state: 'ready',
      models: [
        model('claude::opus', 'Opus 5.6', CLAUDE),
        model('claude::sonnet', 'Sonnet 5.6', CLAUDE),
        model('claude::haiku', 'Haiku 5.5'),
      ],
    },
    'iii',
  ),
  providerInstanceEntry(
    {
      ...BUILT_IN_HARNESS,
      id: 'acp-grok',
      name: 'Grok',
      state: 'sign_in',
      detail: 'Sign in to Grok on this computer first',
    },
    { state: 'ready', models: [] },
    'iii',
  ),
]
const byInstance = new Map(
  HARNESSES.map((entry) => [entry.instanceId, entry.models]),
)

function Fixture() {
  const [pick, setPick] = useState<ModelPick>({
    instanceId: 'iii',
    model: 'acme::model-1',
  })
  const [chosen, setChosen] = useState<
    Record<string, ReadonlyArray<ProviderOptionSelection> | undefined>
  >({})
  const [favorites, setFavorites] = useState<ModelPick[]>([])
  const key = `${pick.instanceId}/${pick.model}`
  const traits = {
    instanceId: pick.instanceId,
    model: pick.model,
    models: byInstance.get(pick.instanceId) ?? [],
    modelOptions: chosen[key],
    onModelOptionsChange: (
      next: ReadonlyArray<ProviderOptionSelection> | undefined,
    ) => setChosen((all) => ({ ...all, [key]: next })),
  }
  const { suffix, detail } = describeComposerEffort(traits, 'label', 'sm')
  return (
    <main className="flex h-dvh items-end justify-end p-4">
      <ProviderModelPicker
        activeInstanceId={pick.instanceId}
        model={pick.model}
        instanceEntries={HARNESSES}
        modelOptionsByInstance={byInstance}
        favorites={favorites}
        onToggleFavorite={(instanceId, slug) =>
          setFavorites((all) => {
            const rest = all.filter(
              (one) => one.instanceId !== instanceId || one.model !== slug,
            )
            return rest.length < all.length
              ? rest
              : [...all, { instanceId, model: slug }]
          })
        }
        onInstanceModelChange={(instanceId, slug) =>
          setPick({ instanceId, model: slug })
        }
        onOpenProviderSetup={() => {}}
        onAddProvider={() => {}}
        triggerSuffix={suffix}
        triggerDetail={detail}
        // `plain` is a field that stores only a model.
        {...(plain
          ? {}
          : {
              effortColumn: <ComposerEffortColumn traits={traits} />,
              footer: <ComposerPickerFooter traits={traits} />,
            })}
      />
    </main>
  )
}

const at = new URLSearchParams(window.location.search).get('at')

createRoot(document.getElementById('root') as HTMLElement).render(
  <QueryClientProvider client={new QueryClient()}>
    <TooltipProvider>
      {/* `look` draws one whatever is chosen. */}
      <PickerLookContext value={parsePickerLook(`ade:${query.get('look')}`)}>
        {at ? <ConsolePicker at={at} /> : <Fixture />}
      </PickerLookContext>
    </TooltipProvider>
  </QueryClientProvider>,
)
