import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { ModelPicker } from '../src/components/chat/ModelPicker'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import type { ModelOption, ThinkingLevel } from '../src/types/chat'
import '../src/index.css'

const EFFORTS = ['low', 'medium', 'high', 'xhigh'].map((effort) => ({ effort }))

const PROVIDERS = [
  ['acme', 'Acme', 14],
  ['borealis', 'Borealis', 9],
  ['cobalt', 'Cobalt', 3],
] as const

const options: ModelOption[] = PROVIDERS.flatMap(([id, name, count]) =>
  Array.from({ length: count }, (_, index) => ({
    id: `${id}::model-${index + 1}`,
    label: `${name} model ${index + 1}`,
    // Every third model has a fixed effort, so the effort row changes too.
    ...(index % 3 === 2
      ? { supportsThinking: false }
      : { supportsThinking: true, reasoningEfforts: EFFORTS }),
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

function Fixture() {
  const [value, setValue] = useState('acme::model-1')
  const [effort, setEffort] = useState<ThinkingLevel>('medium')
  // `?at=top` puts the trigger near the top, where the picker opens below it.
  const top = new URLSearchParams(window.location.search).get('at') === 'top'
  return (
    <main
      className={`flex h-dvh justify-end p-4 ${top ? 'items-start' : 'items-end'}`}
    >
      <ModelPicker
        value={value}
        options={options}
        providers={providers}
        thinkingLevel={effort}
        onChange={setValue}
        onThinkingLevelChange={setEffort}
        showRefresh={false}
        triggerAppearance="subtle"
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
