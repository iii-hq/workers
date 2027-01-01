import { CircleAlert, ListChecks, X } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { IconButton } from '@/components/ui/IconButton'
import { Skeleton } from '@/components/ui/Skeleton'
import {
  type GrantChat,
  type GrantGroup,
  listStandingGrants,
  type StandingGrant,
  type StandingGrants,
} from '@/lib/backend/standing-grants'
import { errText } from '@/lib/errors'

// viewport: phone chrome — the gutters and touch sizes of the phone sheet vs
// the dialog; see viewport-breakpoint-conformance.test.ts.

interface GrantsDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** This chat, and the sub-agents' of it. */
  chats: readonly GrantChat[]
  claudeCode: boolean
  /** A turn runs in this chat or in one of its sub-agents. */
  busy: boolean
  /** A removal was tried: what this chat shows of its settings may be old. */
  onChanged?: () => void
  /** Opens the list new conversations start with. */
  onEditDefaults: () => void
}

/**
 * What runs without asking because the person said "always", and the way back
 * from each. Read from the workers on opening: the grants live there, not in
 * this console.
 */
export function GrantsDialog({
  open,
  onOpenChange,
  chats,
  claudeCode,
  busy,
  onChanged,
  onEditDefaults,
}: GrantsDialogProps) {
  const [list, setList] = useState<StandingGrants | null>(null)
  // The row being taken back, and why the last one was not.
  const [removing, setRemoving] = useState<string | null>(null)
  const [failed, setFailed] = useState<{ key: string; why: string } | null>(
    null,
  )
  const chatsRef = useRef(chats)
  chatsRef.current = chats
  const readRef = useRef(0)
  const read = useCallback(async () => {
    const mine = ++readRef.current
    const next = await listStandingGrants(chatsRef.current, claudeCode)
    if (mine === readRef.current) setList(next)
  }, [claudeCode])
  useEffect(() => {
    if (!open) return
    setList(null)
    setFailed(null)
    void read()
    return () => {
      readRef.current++
    }
  }, [open, read])

  const run = async (key: string, remove: () => Promise<void>) => {
    if (removing) return
    setRemoving(key)
    setFailed(null)
    try {
      await remove()
    } catch (error) {
      setFailed({ key, why: errText(error) })
    }
    // What the worker has now, whether it took it or not.
    onChanged?.()
    await read()
    setRemoving(null)
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        variant="sheet"
        className="flex max-h-[85dvh] flex-col overflow-hidden sm:max-w-lg"
      >
        <div className="flex shrink-0 flex-col gap-1 pr-10 max-sm:pl-2">
          <DialogTitle>What runs without asking</DialogTitle>
          <DialogDescription>
            What this conversation and its sub-agents run with no prompt. Remove
            one and it asks again.
          </DialogDescription>
        </div>
        <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto overscroll-contain px-2 pb-2 sm:px-0">
          {list === null ? (
            <div
              role="status"
              aria-label="Loading"
              className="flex flex-col gap-3"
            >
              <Skeleton className="h-4 w-1/3" />
              <Skeleton className="h-11 w-full" />
              <Skeleton className="h-11 w-full" />
            </div>
          ) : (
            <>
              {list.incomplete ? (
                <div role="alert" className="flex items-center gap-2 text-sm">
                  <CircleAlert
                    aria-hidden="true"
                    className="size-4 shrink-0 text-alert"
                  />
                  <span className="min-w-0 flex-1">
                    Part of the list could not be read.
                  </span>
                  <Button
                    variant="secondary"
                    size="touch"
                    className="sm:h-control-sm"
                    onClick={() => void read()}
                  >
                    Try again
                  </Button>
                </div>
              ) : null}
              {list.groups.length === 0 && !list.incomplete ? (
                <p className="py-4 text-sm text-pretty text-ink-faint">
                  Nothing yet. What you allow with “Always…” shows up here.
                </p>
              ) : null}
              {list.groups.map((group) => (
                <Group
                  key={group.key}
                  group={group}
                  busy={busy}
                  removing={removing}
                  failed={failed}
                  onRemove={run}
                />
              ))}
            </>
          )}
        </div>
        <div className="shrink-0 border-t border-edge pt-2 max-sm:px-2">
          <Button
            variant="ghost"
            size="touch"
            className="-ml-2.5 sm:h-control-lg"
            onClick={onEditDefaults}
          >
            <ListChecks aria-hidden="true" />
            Allowlist for new conversations
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}

function Group({
  group,
  busy,
  removing,
  failed,
  onRemove,
}: {
  group: GrantGroup
  busy: boolean
  removing: string | null
  failed: { key: string; why: string } | null
  onRemove: (key: string, remove: () => Promise<void>) => Promise<void>
}) {
  const waits = group.needsIdle === true && busy
  const id = (grant: StandingGrant) => `${group.key}/${grant.key}`
  const { removeAll } = group
  return (
    <section aria-label={group.title} className="flex flex-col">
      <div className="flex min-w-0 items-start gap-2">
        <div className="flex min-w-0 flex-1 flex-col">
          <h3 className="text-sm font-semibold wrap-anywhere">{group.title}</h3>
          <p className="text-body text-pretty text-ink-faint">
            {waits
              ? 'You can remove these once the agent stops working.'
              : group.note}
          </p>
        </div>
        {removeAll ? (
          <Button
            variant="secondary"
            size="touch"
            className="sm:h-control-sm"
            disabled={removing !== null}
            onClick={() => void onRemove(group.key, removeAll)}
          >
            Remove all
          </Button>
        ) : null}
      </div>
      {failed?.key === group.key ? <Failed why={failed.why} /> : null}
      <ul className="flex flex-col divide-y divide-edge">
        {group.grants.map((grant) => (
          <li key={grant.key} className="flex flex-col py-1">
            <div className="flex min-h-11 min-w-0 items-center gap-2">
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="font-geist-mono text-body wrap-anywhere">
                  {grant.rule}
                </span>
                {grant.plain || grant.removing ? (
                  <span className="text-body wrap-anywhere text-ink-faint">
                    {grant.removing
                      ? 'Removed. It stops with the agent’s next step.'
                      : grant.plain}
                  </span>
                ) : null}
              </span>
              {grant.remove && !grant.removing ? (
                <IconButton
                  size="touch"
                  label={`Remove ${grant.rule}`}
                  tooltip="Ask again for this"
                  disabled={waits || removing !== null}
                  aria-busy={removing === id(grant) || undefined}
                  onClick={() => {
                    if (grant.remove) void onRemove(id(grant), grant.remove)
                  }}
                >
                  <X aria-hidden="true" className="size-4" />
                </IconButton>
              ) : null}
            </div>
            {failed?.key === id(grant) ? <Failed why={failed.why} /> : null}
          </li>
        ))}
      </ul>
    </section>
  )
}

function Failed({ why }: { why: string }) {
  return (
    <p role="alert" className="flex min-w-0 gap-2 pb-1 text-body wrap-anywhere">
      <CircleAlert
        aria-hidden="true"
        className="mt-0.5 size-4 shrink-0 text-alert"
      />
      <span className="min-w-0">{why}</span>
    </p>
  )
}
