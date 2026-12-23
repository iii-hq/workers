import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { ChatSettingsSheet } from '../src/components/chat/ChatSettingsSheet'
import { ModelPicker } from '../src/components/chat/ModelPicker'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import type { ModelOption, SpeedLevel, ThinkingLevel } from '../src/types/chat'
import '../src/index.css'

const EFFORTS = ['low', 'medium', 'high', 'xhigh'].map((effort) => ({ effort }))

const PROVIDERS = [
  ['acme', 'Acme', 14],
  ['borealis', 'Borealis', 9],
  ['cobalt', 'Cobalt', 3],
] as const

const allOptions: ModelOption[] = PROVIDERS.flatMap(([id, name, count]) =>
  Array.from({ length: count }, (_, index) => ({
    id: `${id}::model-${index + 1}`,
    label: `${name} model ${index + 1}`,
    // Every third model has a fixed effort, so the effort row changes too.
    ...(index % 3 === 2
      ? { supportsThinking: false }
      : { supportsThinking: true, reasoningEfforts: EFFORTS }),
    speeds: [{ speed: 'fast' }],
  })),
)

const providers = [
  ...PROVIDERS.map(([id, name]) => ({
    id,
    display_name: name,
    supports_model_listing: true,
    credential_env_var: `${id.toUpperCase()}_API_KEY`,
    configured: true,
    available: true,
  })),
  {
    id: 'dune',
    display_name: 'Dune',
    supports_model_listing: true,
    credential_env_var: 'DUNE_API_KEY',
    configured: false,
    available: true,
  },
]

/**
 * `?stars=2,3,4` stars those Acme models (saved the way they were before a
 * favorite had a harness), `?stars=none` none; `?models=4` offers only that
 * many, a list with nothing to scroll.
 */
const query = new URLSearchParams(window.location.search)
const stars = query.get('stars') ?? '1,2,3,4,5'
if (stars !== 'none') {
  localStorage.setItem(
    'iii-chat-pinned-models',
    JSON.stringify(
      stars
        .split(',')
        .map((n) => ({ id: `acme::model-${n}`, effort: 'default' })),
    ),
  )
}
const options = allOptions.slice(0, Number(query.get('models') ?? 99))

function Fixture() {
  const [value, setValue] = useState('acme::model-1')
  const [effort, setEffort] = useState<ThinkingLevel>('medium')
  const [speed, setSpeed] = useState<SpeedLevel>('standard')
  // `?at=top` puts the trigger near the top, where the picker opens below it;
  // `?at=left` holds its left edge, so a longer label moves its right one;
  // `?at=wide` lets it fill the row, as a form field does.
  const at = query.get('at')
  if (at === 'sheet') {
    return (
      <ChatSettingsSheet
        open
        onOpenChange={() => {}}
        model={value}
        modelOptions={options}
        permissionMode="manual"
        thinkingLevel={effort}
        onModelChange={setValue}
        onThinkingLevelChange={setEffort}
        onPermissionModeChange={() => {}}
      />
    )
  }
  return (
    <main
      className={`flex h-dvh p-4 ${at === 'top' ? 'items-start' : 'items-end'} ${at === 'left' ? 'pl-120' : 'justify-end'}`}
    >
      <ModelPicker
        value={value}
        options={options}
        providers={providers}
        thinkingLevel={effort}
        onChange={setValue}
        onThinkingLevelChange={setEffort}
        speed={speed}
        onSpeedChange={setSpeed}
        showRefresh={false}
        triggerAppearance={at === 'wide' ? 'default' : 'subtle'}
        className={at === 'wide' ? 'w-full' : undefined}
      />
    </main>
  )
}

createRoot(document.getElementById('root') as HTMLElement).render(
  <QueryClientProvider client={new QueryClient()}>
    <TooltipProvider>
      <Fixture />
    </TooltipProvider>
  </QueryClientProvider>,
)
