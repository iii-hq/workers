import type { Meta, StoryObj } from '@storybook/react-vite'
import { useState } from 'react'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import { BUILT_IN_HARNESS, type HarnessEntry } from '@/lib/harnesses'
import type { ModelOption } from '@/types/chat'
import { Composer } from './Composer'
import { EmptyState } from './EmptyState'
import { ComposerHarnessNotice } from './HarnessNotice'

/* A made-up agent, with the longest name and words a real one has. */
const AGENT: HarnessEntry = {
  ...BUILT_IN_HARNESS,
  id: 'acp-grok-build-cursor',
  name: 'Grok Build (Cursor)',
  worker: 'acp-client',
  description: '',
  notice: {
    text: 'Grok Build (Cursor) runs on your Cursor account. Cursor bills it to your plan, separately from an xAI or Grok subscription. Your messages and the code it reads go to Cursor. It also runs the hooks and MCP servers in the project’s Cursor settings without asking, so only use it in folders you trust.',
    url: new URL('https://cursor.com/pricing'),
  },
  full_only: true,
  capabilities: { ...BUILT_IN_HARNESS.capabilities, profiles: false },
}
const MODELS: ModelOption[] = [
  { id: 'grok-build-1', label: 'Grok Build 1', contextWindow: 256_000 },
  { id: 'grok-build-1-fast', label: 'Grok Build 1 Fast' },
]

function NewChat({
  harness = AGENT,
  startsOn = 'manual',
  fresh = true,
}: {
  harness?: HarnessEntry
  startsOn?: PermissionMode
  fresh?: boolean
}) {
  const [mode, setMode] = useState<PermissionMode>(startsOn)
  const [model, setModel] = useState(MODELS[0].id)
  return (
    <section className="conversation-surface @container flex h-dvh min-w-0 flex-col bg-bg text-ink">
      <div
        className="chat-conversation-body flex min-h-0 flex-1 flex-col"
        data-welcome={fresh || undefined}
      >
        {fresh ? (
          <EmptyState variant="ready" />
        ) : (
          <div className="min-h-0 flex-1" />
        )}
        <footer className="px-4 pt-2 pb-6">
          <div className="mx-auto max-w-190">
            <ComposerHarnessNotice
              harness={harness}
              fresh={fresh}
              mode={mode}
              disabled={false}
              onFull={() => setMode('full')}
            />
            <Composer
              model={model}
              modelOptions={MODELS}
              onModelChange={setModel}
              thinkingLevel="default"
              onThinkingLevelChange={() => {}}
              permissionMode={mode}
              onPermissionModeChange={setMode}
              harness={harness.id}
              harnessControls={harness.capabilities}
              harnessChoice={{
                entries: [BUILT_IN_HARNESS, harness],
                reasonFor: () => null,
                note: null,
                onPick: () => ({ asks: false }),
                onOpen: () => {},
              }}
              autoFocus={false}
              onSubmit={() => {}}
            />
          </div>
        </footer>
      </div>
    </section>
  )
}

const meta = {
  title: 'Chat/HarnessNotice',
  component: NewChat,
  parameters: { layout: 'fullscreen' },
} satisfies Meta<typeof NewChat>
export default meta
type Story = StoryObj<typeof meta>

/** Both, before the first message of a chat on Manual. */
export const NewChatOnManual: Story = {}
export const NewChatOnFull: Story = { args: { startsOn: 'full' } }
/** After the first message only the line about Full is left. */
export const StartedChatOnAuto: Story = {
  args: { startsOn: 'auto', fresh: false },
}
/** The longest text a harness worker lets through, one word without a break. */
export const LongestNotice: Story = {
  args: {
    harness: {
      ...AGENT,
      name: 'Kanban Ticket Triage & Release Notes Writer 2027',
      notice: {
        text: `${'Your messages and the code it reads go to a server of its maker. '.repeat(5)}${'account-'.repeat(9)}`,
        url: new URL(
          'https://plans-and-billing.customers.northwind-industries-holdings.example.com/',
        ),
      },
    },
  },
}
