import { Eye } from '@iii-workers/icons'
import { type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Skeleton } from '@/components/ui/Skeleton'
import { StatusPanel } from '@/components/ui/StatusPanel'
import {
  consultSideChat,
  describeSideChatError,
  type SideChatConsult,
} from '@/lib/backend/side-chats'
import type { SideChatConsults } from '@/lib/chat-aside'
import type { ProviderListEntry } from '@/lib/models-catalog'
import { agreeToProvider, useAgreedTo } from '@/lib/side-chat-consent'
import {
  CATALOG_MODEL_KEY_SEP,
  type ModelId,
  type ModelOption,
} from '@/types/chat'
import { ModelPicker } from './ModelPicker'
import { formatModelLabel, providerName } from './model-picker-presentation'

/**
 * A side chat that consults its conversation (chat-harnesses H34): a model of
 * its own reads what the person and another agent said. Which one, whether it
 * is there and whether its provider may read along is settled before anything
 * can be sent.
 */
export interface ConsultView {
  /** What has to be settled first, above the composer; null: nothing. */
  gate: ReactNode
  /** The model that reads, by name, and its catalog key. */
  label: string
  model?: string
  /** The model and who runs it, for the line above the composer. */
  meta: string | null
  /** The provider the person agreed to, for the send. */
  agreed: string | null
  /** Open the choice of another model; absent while the gate offers it. */
  choose?: () => void
  /** What a screen reader hears when it comes up. */
  announce: string
}

/** Big enough for a finger. */
const TOUCH = 'pointer-coarse:min-h-control-touch'

/** A subscription's provider says its product; the question names the company. */
const COMPANIES: Record<string, string> = {
  'openai-codex': 'OpenAI (Codex)',
}

export function useSideChatConsult({
  sideChatId,
  consults,
  modelOptions,
  catalogLoading,
  providers,
  onSettled,
}: {
  sideChatId: string | null
  /** What the session says of itself; null: not such a side chat. */
  consults: SideChatConsults | null
  modelOptions: ModelOption[]
  catalogLoading: boolean
  providers: readonly ProviderListEntry[]
  /** The person answered: the composer takes the caret. */
  onSettled: () => void
}): ConsultView | null {
  const [read, setRead] = useState<{
    id: string
    consult?: SideChatConsult
    error?: string
  } | null>(null)
  const [choosingId, setChoosingId] = useState<string | null>(null)
  const id = consults ? sideChatId : null
  const lastRef = useRef(0)
  const ask = useCallback(
    async (chosen?: { model: string; provider: string }) => {
      if (!id) return
      const mine = ++lastRef.current
      try {
        const consult = await consultSideChat(id, chosen)
        if (mine === lastRef.current) setRead({ id, consult })
      } catch (error) {
        if (mine !== lastRef.current) return
        setRead({ id, error: describeSideChatError(error) })
      }
    },
    [id],
  )
  // Read again when the setting changes, also from another app.
  const setting = `${consults?.provider ?? ''}/${consults?.model ?? ''}`
  // biome-ignore lint/correctness/useExhaustiveDependencies: setting stands for a change of the model
  useEffect(() => {
    void ask()
    return () => {
      lastRef.current += 1
    }
  }, [ask, setting])

  // biome-ignore lint/correctness/useExhaustiveDependencies: a choice left open ends with its side chat
  useEffect(() => () => setChoosingId(null), [id])

  const now = read?.id === id ? read : null
  const consult = now?.consult
  // Its provider was set up meanwhile, or came back: ask again.
  const missing =
    consult && !consult.available
      ? [consult.provider, consult.model].join(CATALOG_MODEL_KEY_SEP)
      : null
  const isThere = modelOptions.some((option) => option.id === missing)
  useEffect(() => {
    if (isThere) void ask()
  }, [isThere, ask])

  const agreed = useAgreedTo(consult?.provider ?? null)
  if (!consults || !id) return null

  const harness = consult?.harness_name ?? consults.name
  const provider = consult?.provider ?? ''
  const company =
    COMPANIES[provider] ??
    providerName(
      provider,
      providers.find((row) => row.id === provider)?.display_name,
    ) ??
    provider
  // Without a name in the catalogue the harness says `provider/model`.
  const named = consult?.display_name ?? consult?.model ?? ''
  const label = formatModelLabel(
    named.startsWith(`${provider}/`) ? (consult?.model ?? named) : named,
  )
  const key = consult && [consult.provider, consult.model]
  const chosen = key ? (key.join(CATALOG_MODEL_KEY_SEP) as ModelId) : null
  const choosing = choosingId === id
  const view = {
    label,
    ...(chosen ? { model: chosen } : {}),
    agreed: agreed && consult ? consult.provider : null,
  }
  const picker = (
    <ModelPicker
      value={chosen}
      options={modelOptions}
      loading={catalogLoading}
      thinkingLevel="default"
      showReasoningEffort={false}
      onThinkingLevelChange={() => {}}
      onChange={(next) => {
        const [provider, ...model] = next.split(CATALOG_MODEL_KEY_SEP)
        setChoosingId(null)
        // The phone's sheet closes once this is done.
        return ask({
          provider,
          model: model.join(CATALOG_MODEL_KEY_SEP),
        }).then(onSettled)
      }}
    />
  )
  const panel = (
    headline: string,
    detail: string,
    action: ReactNode,
    variant: 'info' | 'warn' | 'alert' = 'info',
  ) => (
    <StatusPanel
      variant={variant}
      icon={<Eye />}
      role="group"
      aria-label={headline}
      data-side-chat-consult=""
      className="mb-2"
      headline={headline}
      detail={
        <>
          {detail}
          <span className="mt-2 flex flex-wrap items-center gap-1.5">
            {action}
          </span>
        </>
      }
    />
  )

  const retry = (
    <Button
      size="sm"
      className={TOUCH}
      variant="secondary"
      onClick={() => void ask()}
    >
      Retry
    </Button>
  )
  if (now?.error) {
    return {
      ...view,
      meta: null,
      announce: 'Nobody can answer here yet',
      gate: panel(
        'Nobody can answer here yet',
        now.error,
        <>
          {retry}
          {picker}
        </>,
        'alert',
      ),
    }
  }
  if (!consult) {
    return {
      ...view,
      meta: null,
      announce: 'Checking who answers here',
      gate: (
        <div aria-busy="true" className="mb-2 px-1">
          <Skeleton className="h-3 w-48" />
        </div>
      ),
    }
  }
  if (!consult.available) {
    return {
      ...view,
      meta: null,
      announce: `${label} is not available`,
      gate: panel(
        `${label} is not available`,
        `It would read this ${harness} conversation and answer here, but ${company} has no such model on this engine. Choose another one, or set up ${company}.`,
        <>
          {picker}
          {retry}
        </>,
        'warn',
      ),
    }
  }
  if (consult.needs_yes && !agreed) {
    return {
      ...view,
      meta: null,
      announce: `Let ${company} read this conversation?`,
      gate: panel(
        `Let ${company} read this conversation?`,
        `${label} from ${company} answers here. It gets this conversation word for word, also what is added later, with ${harness}'s commands and what they returned, the path of the folder, and what it reads of files, commands and the web. Your yes to ${company} counts for every conversation you open a side chat of in this browser.`,
        <>
          <Button
            size="sm"
            className={TOUCH}
            onClick={() => {
              setChoosingId(null)
              agreeToProvider(consult.provider)
              onSettled()
            }}
          >
            Allow {company}
          </Button>
          {picker}
        </>,
      ),
    }
  }
  return {
    ...view,
    meta: `${label} from ${company} reads the conversation`,
    announce: choosing ? 'Who answers here?' : '',
    ...(choosing ? {} : { choose: () => setChoosingId(id) }),
    gate: choosing
      ? panel(
          'Who answers here?',
          `The model you choose reads this ${harness} conversation.`,
          <>
            {picker}
            <Button
              size="sm"
              className={TOUCH}
              variant="ghost"
              onClick={() => {
                setChoosingId(null)
                onSettled()
              }}
            >
              Keep {label}
            </Button>
          </>,
        )
      : null,
  }
}
