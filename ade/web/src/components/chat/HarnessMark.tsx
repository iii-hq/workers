import { III_MARK_DOTS, III_MARK_STEMS, III_MARK_VIEWBOX } from '@/lib/iii-mark'
import { bundledProviderMark } from '@/lib/provider-marks'
import { cn } from '@/lib/utils'
import { ProviderIcon } from './ProviderIcon'

/**
 * The provider marks this console ships that also name a harness, by harness
 * id: acp-client's agents are `acp-<key>`. Claude Code's is its provider's,
 * Codex's OpenAI's, Grok's xAI's. A harness without one gets the
 * initial-letter tile.
 */
const MARK_FOR_HARNESS: Record<string, string> = {
  'acp-antigravity': 'antigravity',
  'acp-claude': 'claude-code',
  'acp-codex': 'openai-codex',
  'acp-copilot': 'github-copilot',
  'acp-cursor': 'cursor',
  'acp-gemini': 'gemini',
  'acp-grok': 'xai',
  'acp-kimi': 'kimi',
  'acp-opencode': 'opencode-go',
  cursor: 'cursor',
}

/** iii's mark, in the text colour: the brand geometry (`lib/iii-mark`). */
function IiiMark({ className }: { className?: string }) {
  return (
    <svg
      viewBox={III_MARK_VIEWBOX}
      aria-hidden="true"
      data-harness-mark="iii"
      className={cn('size-4 shrink-0 fill-current', className)}
    >
      {[...III_MARK_DOTS, ...III_MARK_STEMS].map((rect) => (
        <rect key={`${rect.x},${rect.y}`} {...rect} />
      ))}
    </svg>
  )
}

/**
 * A harness's mark at the shared 16px icon size (chat harnesses D7): in the
 * composer's Harness chip, the chat list, the header and Settings.
 */
export function HarnessMark({
  harnessId,
  name,
  className,
}: {
  harnessId: string
  /** The harness's name, for the initial-letter fallback. */
  name?: string
  className?: string
}) {
  if (harnessId === 'iii') return <IiiMark className={className} />
  const markId = MARK_FOR_HARNESS[harnessId] ?? harnessId
  return (
    <ProviderIcon
      iconSvg={bundledProviderMark(markId)}
      label={name || harnessId}
      providerId={markId}
      className={className}
    />
  )
}
