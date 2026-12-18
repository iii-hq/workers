import { harnessLogo } from '@/lib/harness-marks'
import type { HarnessEntry } from '@/lib/harnesses'
import { III_MARK_DOTS, III_MARK_STEMS, III_MARK_VIEWBOX } from '@/lib/iii-mark'
import { bundledProviderMark } from '@/lib/provider-marks'
import { cn } from '@/lib/utils'
import { ProviderIcon } from './ProviderIcon'

/**
 * The provider marks this console ships that also name a harness, by harness
 * id, for the harnesses whose catalogue row names no `mark`: acp-client's
 * agents are `acp-<key>`. Claude Code's is its provider's, Codex's OpenAI's,
 * Grok's xAI's.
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
 * composer's Harness chip, the chat list, the header and Settings. The first
 * mark this console ships among the catalogue row's `mark`, this console's
 * map by harness id and the id itself, in its brand colour; else the row's
 * own `icon_svg` in the text colour; else the initial-letter tile (H20).
 */
export function HarnessMark({
  harness,
  className,
}: {
  /** The harness's catalogue row (`harnessEntry`). */
  harness: Pick<HarnessEntry, 'id' | 'name' | 'mark' | 'icon_svg'>
  className?: string
}) {
  if (harness.id === 'iii') return <IiiMark className={className} />
  // The catalogue row's own `mark` first (a harness this console has no
  // entry for names the logo it shares), then the harness id.
  const logo = [harness.mark, harness.id]
    .filter((key): key is string => Boolean(key))
    .map(harnessLogo)
    .find(Boolean)
  // A colour logo is drawn as its maker drew it; a mask would flatten it
  // to one colour (and a mark on its own tile to a square).
  if (logo?.colour) {
    return (
      <img
        alt=""
        aria-hidden
        data-harness-mark="logo"
        src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(logo.svg)}`}
        className={cn('size-4 shrink-0', className)}
        draggable={false}
      />
    )
  }
  const markId = logo
    ? undefined
    : [harness.mark, MARK_FOR_HARNESS[harness.id], harness.id].find(
        (id) => bundledProviderMark(id) !== undefined,
      )
  return (
    <ProviderIcon
      iconSvg={
        logo?.svg ?? (markId ? bundledProviderMark(markId) : harness.icon_svg)
      }
      label={harness.name || harness.id}
      providerId={markId}
      className={className}
    />
  )
}
