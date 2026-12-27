import { StrictMode, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { RichComposerFromProps } from '../src/components/chat/composer/tiptap/like-classic/props.fixture'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import '../src/index.css'
import type { SkillEntry } from '../src/lib/backend/directory-prompts'
import { holdComposerPlace } from '../src/lib/composer-place'
import { __setIiiClientDepsForTests } from '../src/lib/iii-client'
import { seedSkillPhrasesForTests } from '../src/lib/skill-phrase-source'

const skill = (
  id: string,
  title: string,
  description: string,
  phrases: string[],
  phrases_by: SkillEntry['phrases_by'],
  source: SkillEntry['source'],
): SkillEntry => ({
  id,
  title,
  description,
  phrases,
  phrases_by,
  source,
  modified_at: '',
  disable_model_invocation: false,
})

seedSkillPhrasesForTests([
  skill(
    'babysit-pr',
    'Babysit a pull request',
    'Follows a pull request through checks and review until it is merged, and fixes what comes up.',
    ['babysit', 'keep an eye on'],
    'person',
    { kind: 'global' },
  ),
  skill(
    'kit/release-notes',
    'Release notes',
    'Writes the notes of a release from its commits.',
    ['release notes'],
    'skill',
    { kind: 'kit', kit: 'acme/writing' },
  ),
])

// A made-up judge: a sentence with "CI" in it means the first skill. Nothing
// else answers here, and what it was asked is on the page for the test.
const asked: string[] = []
const answerOf = (id: string, payload: unknown): unknown => {
  if (id === 'engine::functions::list') {
    return {
      functions: [
        { function_id: 'judge::evaluate' },
        {
          function_id: 'kanban::command::standup',
          worker_name: 'kanban',
          metadata: { command: { name: 'standup', description: 'Made up' } },
        },
      ],
    }
  }
  if (id === 'judge::models::list') {
    return { status: 'ok', models: [{ name: 'made-up' }] }
  }
  if (id !== 'judge::evaluate') return new Promise(() => {})
  const { evaluations } = payload as {
    evaluations: { state: { sentence: string } }[]
  }
  const { sentence } = evaluations[0].state
  asked.push(sentence)
  const choice = sentence.includes('CI') ? 'babysit-pr' : 'none of these'
  return {
    status: 'ok',
    results: { sentence: { answers: { skill: { choice, confidence: 0.95 } } } },
  }
}
const engine = {
  call: async ({
    function_id,
    payload,
  }: {
    function_id: string
    payload: unknown
  }) => answerOf(function_id, payload),
  registerFunction: () => ({ unregister: () => {} }),
  observe: () => ({ id: 'none', dispose: async () => {} }),
  addConnectionStateListener: () => () => {},
  shutdown: async () => {},
}
__setIiiClientDepsForTests({
  resolveWsUrl: () => 'ws://made-up.invalid/ws',
  resolveNamespace: async () => undefined,
  savedEngine: () => undefined,
  registerWorker: () =>
    engine as unknown as ReturnType<
      typeof import('iii-browser-sdk').registerWorker
    >,
})
Object.assign(window, { asked })

// What `host.chat.holdPlace` gives a worker's page, for the test to dictate.
Object.assign(window, { holdPlace: holdComposerPlace })

const nothing = () => {}

function Page() {
  const [sent, setSent] = useState<object | null>(null)
  return (
    <TooltipProvider>
      <main className="flex h-dvh flex-col justify-end gap-3 p-3">
        <output data-sent="" className="text-sm break-words text-ink-faint">
          {sent && JSON.stringify(sent)}
        </output>
        <RichComposerFromProps
          model="acme::model-1"
          modelOptions={[{ id: 'acme::model-1', label: 'Acme model 1' }]}
          permissionMode="manual"
          thinkingLevel="default"
          autoFocus
          onModelChange={nothing}
          onThinkingLevelChange={nothing}
          onPermissionModeChange={nothing}
          onOpenFileMention={nothing}
          onSubmit={setSent}
        />
      </main>
    </TooltipProvider>
  )
}

createRoot(document.getElementById('root') as HTMLElement).render(
  <StrictMode>
    <Page />
  </StrictMode>,
)
