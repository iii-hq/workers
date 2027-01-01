import { useDateTimeFormat } from '@iii-dev/console-ui/hooks'
import { TriangleAlert } from '@iii-workers/icons'
import { type ReactNode, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Pressable } from '@/components/ui/Pressable'
import { getDefaultBackend } from '@/lib/backend'
import {
  type ClaudeAccounts,
  dismissSuggestion,
  useClaudeAccounts,
} from '@/lib/backend/claude-accounts'
import {
  moreUsed,
  type ProviderQuota,
  quotaLabel,
  quotaLine,
  useProviderQuotas,
} from '@/lib/backend/provider-quota'
import {
  FOOTER_TITLE,
  mostRoom,
  NOT_NOW,
  ringLine,
  ringsLabel,
  ringsOrder,
  suggestionBody,
  suggestionTitle,
  suggestionUse,
} from '@/lib/claude-accounts-words'
import { useConversationsCtxOptional } from '@/lib/conversations-context'
import { requestModelLibrary } from '@/lib/model-library/open'
import { AccountDot } from './AccountCard'
import {
  type AccountActions,
  AccountsStatus,
  useAccountActions,
} from './AccountCards'
import { ClaudeAccountsDialog } from './ClaudeAccountsDialog'
import { requestClaudeAccountsDialog } from './claude-accounts-dialog-request'
import { formatProviderLabel } from './model-picker-presentation'
import { ProviderIcon } from './ProviderIcon'
import { UsageRing } from './UsageRing'

/**
 * tmux's suggestion card (§4.3.3), when its rules are in suggest mode and
 * have one: "Work, the global account, is at 91%", who has room, "Make
 * Personal global" (or "Sign in to Personal" first) and "Not now". Shown
 * once, above the footer, never in every conversation.
 */
export function SuggestionCard({
  data,
  actions,
}: {
  data: ClaudeAccounts
  actions: AccountActions
}) {
  const [dismissed, setDismissed] = useState<string | null>(null)
  const claude = data.claude
  const s = claude?.suggestion ?? null
  if (!claude || !s || claude.rules.mode !== 'suggest' || dismissed === s.id) {
    return null
  }
  const to = data.account(s.to)
  if (!to) return null
  const signIn = !to.signedIn
  const isMostRoom = mostRoom(claude, s.from)?.id === to.id
  return (
    <div
      role="status"
      data-suggestion={s.id}
      className="flex flex-col gap-2 rounded-xl border border-attention-edge bg-attention-surface px-3.5 py-3"
    >
      <div className="flex gap-2">
        <TriangleAlert
          aria-hidden
          className="mt-0.5 size-4 shrink-0 text-attention"
        />
        <div className="flex min-w-0 flex-col gap-0.5">
          <p className="text-sm font-semibold text-ink">
            {suggestionTitle(data.account(s.from), s.from, s.reason)}
          </p>
          <p className="text-body text-ink-faint">
            {suggestionBody(to, s.to, isMostRoom, s.following, true)}
          </p>
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-2 pl-6 pointer-coarse:[&_button]:h-control-touch">
        <Button
          size="sm"
          data-suggestion-use={to.id}
          disabled={actions.switching}
          onClick={() =>
            signIn ? actions.openSignIn(to) : actions.makeGlobal(to.id)
          }
        >
          <AccountDot color={to.color} />
          {suggestionUse(to.name, signIn)}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => {
            setDismissed(s.id)
            dismissSuggestion(s.id).catch(() => setDismissed(null))
          }}
        >
          {NOT_NOW}
        </Button>
      </div>
    </div>
  )
}

const RINGS_BUTTON =
  'flex min-h-11 items-center gap-2.5 self-start rounded-md px-1.5 py-1 hover:bg-surface-hover'

/** A provider's quota groups take these colour tokens in order. */
const QUOTA_COLORS = ['blue', 'orange', 'green', 'violet', 'pink'] as const

/**
 * A provider's quota row (provider-antigravity's `agy usage`): its mark and
 * a ring per model group, the group's fuller window; a ring's tooltip says
 * both windows. A click opens the provider's settings in the Models dialog,
 * where the worker shows its quota.
 */
function ProviderQuotaRow({ quota }: { quota: ProviderQuota }) {
  useDateTimeFormat()
  const ctx = useConversationsCtxOptional()
  const entry = ctx?.presentProviders.find((p) => p.id === quota.id)
  const label = entry?.display_name ?? formatProviderLabel(quota.id) ?? quota.id
  const style = { now: Date.now() }
  return (
    <Pressable
      data-provider-quota={quota.id}
      aria-label={quotaLabel(label, quota, style)}
      onClick={() =>
        requestModelLibrary({ view: 'provider', providerId: quota.id })
      }
      className={RINGS_BUTTON}
    >
      <ProviderIcon
        iconSvg={entry?.icon_svg}
        label={label}
        providerId={quota.id}
        className="size-5"
      />
      {quota.groups.map((g, i) => (
        <Tooltip key={g.name}>
          <TooltipTrigger
            render={
              <span aria-hidden data-quota-group={g.name} className="flex">
                <UsageRing
                  limit={moreUsed(g)}
                  color={QUOTA_COLORS[i % QUOTA_COLORS.length]}
                />
              </span>
            }
          />
          <TooltipContent side="top">{quotaLine(g, style)}</TooltipContent>
        </Tooltip>
      ))}
    </Pressable>
  )
}

/**
 * The sidebar's usage footer (§4.3.3, D137, D178): one button, the Claude
 * Code mark and a ring per account's week, the global account first, no
 * text; the button's name says every account and a ring's tooltip its own
 * line. The suggestion card above it; a click opens the accounts. Under it,
 * a row per provider whose status reports a quota. `notice` comes before all
 * of it, and shows without any usage too.
 */
export function UsageFooter({ notice }: { notice?: ReactNode }) {
  const realBackend = getDefaultBackend().id === 'real'
  const data = useClaudeAccounts(realBackend)
  const actions = useAccountActions(data)
  const quotas = useProviderQuotas(realBackend)
  const [ownOpen, setOwnOpen] = useState(false)
  const claude =
    data.gate === 'full' && data.claude && data.claude.accounts.length > 0
      ? data.claude
      : null
  if (!claude && quotas.length === 0 && !notice) return null
  const open = () => {
    if (!requestClaudeAccountsDialog()) setOwnOpen(true)
  }
  return (
    <section
      aria-label={FOOTER_TITLE}
      data-usage-footer=""
      // The notice may have nothing to say.
      className="flex shrink-0 flex-col gap-2 border-t border-border px-2 pt-2.5 pb-3 empty:hidden"
    >
      {notice}
      {claude ? (
        <>
          <AccountsStatus data={data} actions={actions} />
          <SuggestionCard data={data} actions={actions} />
          <Pressable
            data-usage-rings=""
            aria-label={ringsLabel(claude.accounts, claude.global)}
            onClick={open}
            className={RINGS_BUTTON}
          >
            <ProviderIcon
              label="Claude Code"
              providerId="claude-code"
              className="size-5"
            />
            {ringsOrder(claude.accounts, claude.global).map((a) => (
              <Tooltip key={a.id}>
                <TooltipTrigger
                  render={
                    <span
                      aria-hidden
                      data-footer-account={a.id}
                      className="flex"
                    >
                      <UsageRing limit={a.usage?.week} color={a.color} />
                    </span>
                  }
                />
                <TooltipContent side="top">
                  {ringLine(a, a.id === claude.global)}
                </TooltipContent>
              </Tooltip>
            ))}
          </Pressable>
          {actions.dialogs}
          {ownOpen ? (
            <ClaudeAccountsDialog open onOpenChange={setOwnOpen} />
          ) : null}
        </>
      ) : null}
      {quotas.map((q) => (
        <ProviderQuotaRow key={q.id} quota={q} />
      ))}
    </section>
  )
}
