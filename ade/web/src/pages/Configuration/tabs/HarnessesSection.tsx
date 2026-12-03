import { useEffect } from 'react'
import { HarnessMark } from '@/components/chat/HarnessMark'
import { Button } from '@/components/shadcn/button'
import { getDefaultBackend } from '@/lib/backend'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import {
  DEFAULT_HARNESS_ID,
  type HarnessEntry,
  harnessEntry,
  harnessStateLabel,
  refreshHarnessCatalog,
  useHarnessCatalog,
} from '@/lib/harnesses'
import { requestModelLibrary } from '@/lib/model-library/open'
import { cn } from '@/lib/utils'
import {
  SettingsList,
  SettingsRow,
  SettingsSection,
} from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

function stateClass(entry: HarnessEntry): string {
  switch (entry.state) {
    case 'sign_in':
      return 'text-warn'
    case 'install':
      return 'text-ink'
    default:
      return 'text-ink-faint'
  }
}

/**
 * Settings › Harnesses (chat harnesses M2): the harnesses on this engine and
 * their state, and the default a new chat starts on. iii's model layer (the
 * providers, their keys and sign-ins) is filed under iii (D15). Renders only
 * on an engine with the catalogue; read again each time it shows.
 */
export function HarnessesSection({ onClose }: { onClose?: () => void }) {
  const caps = useChatCapabilities(getDefaultBackend().id === 'real')
  const catalog = useHarnessCatalog(caps.harnesses)
  useEffect(() => {
    if (caps.harnesses) void refreshHarnessCatalog()
  }, [caps.harnesses])
  if (!caps.harnesses) return null
  const fallback = harnessEntry(catalog, catalog.default)

  return (
    <SettingsSection
      id={GENERAL_ANCHOR.harnesses}
      title="Harnesses"
      description="Who runs a chat. Each harness is a worker. Whichever runs a chat, iii relays it, keeps the transcript where every device can read it, and applies your approvals."
    >
      <SettingsList>
        <SettingsRow
          id={GENERAL_ANCHOR.harnessDefault}
          label="Default for new chats"
          description="The harness a new chat starts on. You can pick another before the first message."
          control={
            <span className="flex items-center gap-2 text-sm text-ink">
              <HarnessMark harnessId={fallback.id} name={fallback.name} />
              {fallback.name}
            </span>
          }
        />
        {catalog.harnesses.map((entry) => (
          <SettingsRow
            key={entry.id}
            data-harness-setting={entry.id}
            label={
              <span className="flex min-w-0 items-center gap-2">
                <HarnessMark harnessId={entry.id} name={entry.name} />
                <span className="truncate">{entry.name}</span>
                <span className="truncate font-mono text-meta font-normal text-ink-faint">
                  {entry.worker}
                </span>
              </span>
            }
            description={
              entry.detail && entry.state !== 'ready'
                ? entry.detail
                : entry.description
            }
            control={
              <span className={cn('text-sm', stateClass(entry))}>
                {harnessStateLabel(entry, '')}
              </span>
            }
            action={
              entry.id === DEFAULT_HARNESS_ID && entry.capabilities.model ? (
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => {
                    onClose?.()
                    requestModelLibrary()
                  }}
                >
                  Models and providers
                </Button>
              ) : undefined
            }
          />
        ))}
      </SettingsList>
    </SettingsSection>
  )
}
