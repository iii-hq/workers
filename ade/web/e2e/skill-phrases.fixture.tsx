import { StrictMode, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { RichComposerFromProps } from '../src/components/chat/composer/tiptap/like-classic/props.fixture'
import { TooltipProvider } from '../src/components/shadcn/tooltip'
import '../src/index.css'
import type { SkillEntry } from '../src/lib/backend/directory-prompts'
import { holdComposerPlace } from '../src/lib/composer-place'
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

// What `host.chat.holdPlace` gives a worker's page, for the test to dictate.
Object.assign(window, { holdPlace: holdComposerPlace })

const nothing = () => {}

function Page() {
  const [sent, setSent] = useState<object | null>(null)
  return (
    <TooltipProvider>
      <main className="flex h-dvh flex-col justify-end gap-3 p-3">
        <output data-sent="" className="text-sm break-words text-ink-faint">
          {JSON.stringify(sent)}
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
