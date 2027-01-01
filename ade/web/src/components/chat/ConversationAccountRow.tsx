import type { Ref } from 'react'
import { useId } from 'react'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectValue,
} from '@/components/shadcn/select'
import { FormSelectTrigger } from '@/components/ui/FormDialog'
import { SheetOptionList } from '@/components/ui/SheetNavigation'
import {
  type ClaudeAccounts,
  FOLLOW_GLOBAL as FOLLOW_GLOBAL_ID,
} from '@/lib/backend/claude-accounts'
import { type ChatProject, parseProjectAccount } from '@/lib/backend/projects'
import {
  ACCOUNT_ROW_LABEL,
  type AccountResolution,
  defaultChoiceLabel,
  globalChoiceLabel,
  NOT_SIGNED_IN,
  noReading,
  resolutionText,
  usable,
  weekPercent,
} from '@/lib/claude-accounts-words'
import { conversationResolution } from '@/lib/conversation-account'
import { ACCOUNT_DEFAULT } from '@/lib/conversation-details'
import { cn } from '@/lib/utils'
import { AccountDot } from './AccountCard'

interface AccountChoice {
  value: string
  label: string
  color?: string
  /** What is left of it, or why it can't run a turn. */
  detail?: string
  disabled?: boolean
}

interface AccountRowInput {
  /** The draft's `claude_account`: `ACCOUNT_DEFAULT`, `"global"` or an id. */
  value: string
  project: Pick<ChatProject, 'name' | 'account'> | null
  data: ClaudeAccounts
  /**
   * The account the engine runs it on when the choice doesn't decide it (a
   * side chat's lock, a sub-agent's parent): the text reads it.
   */
  resolution?: AccountResolution | null
}

/** What can be chosen, and where the choice made now runs. */
function accountChoices({
  value,
  project,
  data,
  resolution: given,
}: AccountRowInput) {
  const claude = data.claude
  const global = claude?.global ?? null
  const globalName = global ? data.nameOf(global) : null
  const projectAccount = project ? parseProjectAccount(project.account) : null
  const resolution =
    given ?? conversationResolution({ choice: value, project, global })
  const items: AccountChoice[] = [
    {
      value: ACCOUNT_DEFAULT,
      label: defaultChoiceLabel({
        hasProject: project !== null,
        projectAccount,
        globalName,
        nameOf: data.nameOf,
      }),
    },
  ]
  // Following the global while the project pins another account; and a
  // conversation that already names `"global"` (another client wrote it,
  // or its project's pin went), whatever its project does.
  if (
    (project && projectAccount?.mode === 'pinned') ||
    value === FOLLOW_GLOBAL_ID
  ) {
    items.push({
      value: FOLLOW_GLOBAL_ID,
      label: globalChoiceLabel(globalName),
    })
  }
  for (const a of claude?.accounts ?? []) {
    const week = weekPercent(a)
    items.push({
      value: a.id,
      label: a.name,
      color: a.color,
      detail: !usable(a)
        ? (noReading(a) ?? NOT_SIGNED_IN)
        : week === null
          ? undefined
          : `${week}% this week`,
      disabled: !usable(a) && a.id !== value,
    })
  }
  if (!items.some((item) => item.value === value)) {
    // A pin to an account that is gone: shown as it is until changed.
    items.push({ value, label: value })
  }
  return {
    items,
    resolution,
    text: resolutionText(resolution, data.nameOf, value === FOLLOW_GLOBAL_ID),
    shown: data.account(resolution.account),
  }
}

/** What the phone's Claude Code account row says: the choice made now. */
export function accountChoiceLabel(input: AccountRowInput): string {
  const { items } = accountChoices(input)
  return items.find((item) => item.value === input.value)?.label ?? ''
}

/** Where the conversation runs, in a line. */
function Resolution({
  resolution,
  color,
  text,
  className,
}: {
  resolution: AccountResolution
  color?: string
  text: string
  className: string
}) {
  return (
    <p
      data-account-resolution={resolution.source}
      className={cn('flex items-center gap-1.5 text-ink-faint', className)}
    >
      {color ? <AccountDot color={color} /> : null}
      <span className="min-w-0">{text}</span>
    </p>
  )
}

/** The account's own page in the phone's Conversation details. */
export function ConversationAccountPage({
  onChange,
  readOnly = false,
  ...input
}: AccountRowInput & {
  onChange: (next: string) => void
  readOnly?: boolean
}) {
  const { items, resolution, text, shown } = accountChoices(input)
  return (
    <div data-conversation-account="" className="flex flex-col gap-3">
      <Resolution
        resolution={resolution}
        color={shown?.color}
        text={text}
        className="text-sm"
      />
      {readOnly ? null : (
        <SheetOptionList
          value={input.value}
          onChange={onChange}
          options={items.map((item) => ({
            value: item.value,
            label: item.label,
            description: item.detail,
            icon: item.color ? <AccountDot color={item.color} /> : undefined,
            disabled: item.disabled,
          }))}
        />
      )}
    </div>
  )
}

/**
 * Conversation details' "Claude Code account" row (§4.3.5): the resolution
 * as text, then a select of the project's account (or the global without a
 * project) and each account, which pins it for this conversation. A side
 * chat reads the text only: its account is locked (D2).
 */
export function ConversationAccountRow({
  onChange,
  readOnly = false,
  triggerRef,
  ...input
}: AccountRowInput & {
  onChange: (next: string) => void
  readOnly?: boolean
  triggerRef?: Ref<HTMLButtonElement>
}) {
  const ids = useId()
  const { items, resolution, text, shown } = accountChoices(input)

  return (
    <div data-conversation-account="" className="flex flex-col gap-1.5">
      <div className="flex flex-wrap items-center gap-3">
        <span
          id={`${ids}-label`}
          className="flex-1 text-body font-medium text-foreground"
        >
          {ACCOUNT_ROW_LABEL}
        </span>
        {readOnly ? null : (
          <Select
            value={input.value}
            onValueChange={(next) => onChange(String(next))}
            items={items.map(({ value: v, label }) => ({ value: v, label }))}
          >
            <FormSelectTrigger
              ref={triggerRef}
              aria-labelledby={`${ids}-label`}
              className="h-9 min-w-44"
            >
              <SelectValue />
            </FormSelectTrigger>
            <SelectContent align="end">
              {items.map((item) => (
                <SelectItem
                  key={item.value}
                  value={item.value}
                  disabled={item.disabled}
                >
                  {item.color ? <AccountDot color={item.color} /> : null}
                  {item.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        )}
      </div>
      <Resolution
        resolution={resolution}
        color={shown?.color}
        text={text}
        className="text-body"
      />
    </div>
  )
}
