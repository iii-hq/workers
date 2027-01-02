import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { Pressable } from '@/components/ui/Pressable'

export type FilesystemAccessAction = 'once' | 'session' | 'always' | 'deny'

interface FilesystemAccessPromptProps {
  /** Canonical root a filesystem grant would target. */
  requestedRoot: string
  /** The session's working directory, if any — shown as "always allowed". */
  workingDir?: string | null
  /** Engine namespace of the held call, when it is not the gate's own. */
  namespace?: string
  /** The gate gives this call one call whatever is chosen: no session/always. */
  onceOnly?: boolean
  onResolve: (action: FilesystemAccessAction) => void | Promise<void>
  /** Footer link to the grants management dialog (§5). */
  onManage?: () => void
  /** Disables every button — set when no resolve handler is wired. */
  disabled?: boolean
}

/**
 * Pending-footer replacement for a `filesystem_access` approval record: the
 * agent tried to touch a path outside the session's allowed folders and the
 * gate parked the call for a human. Offers once / session / always / deny
 * instead of the standard approve/deny/always row. "always allow" gates on
 * a destructive-style confirmation (it edits shell's permanent
 * `fs.host_roots` for every conversation), mirroring `AlwaysAllowButton`.
 */
export function FilesystemAccessPrompt({
  requestedRoot,
  workingDir,
  namespace,
  onceOnly,
  onResolve,
  onManage,
  disabled,
}: FilesystemAccessPromptProps) {
  const [submitting, setSubmitting] = useState<FilesystemAccessAction | null>(
    null,
  )
  const [submitError, setSubmitError] = useState<string | null>(null)
  const [confirmOpen, setConfirmOpen] = useState(false)

  const run = async (action: FilesystemAccessAction) => {
    if (submitting) return
    setSubmitError(null)
    setSubmitting(action)
    try {
      await onResolve(action)
      // Leave `submitting` set; the card clears itself once
      // fcall-approval-cleared (or the resurrected result) lands, exactly
      // like the standard approve/deny/always row.
    } catch (err) {
      setSubmitting(null)
      setSubmitError(err instanceof Error ? err.message : String(err))
    }
  }

  return (
    <div className="border-t border-border px-3 py-2 flex flex-col gap-2">
      <div className="flex flex-col gap-1">
        <div
          // dir=rtl keeps the trailing (most-distinguishing) path segment
          // visible when truncated, matching the working-dir footer banner.
          dir="rtl"
          className="truncate text-left font-mono text-xs text-ink bg-paper-2 px-2 py-1"
          data-iii-must-show="approval"
          title={requestedRoot}
        >
          {requestedRoot}
        </div>
        <p
          role="status"
          aria-live="polite"
          className="font-mono text-meta text-ink-faint"
        >
          {namespace
            ? `the approved function reached this folder in namespace ${namespace} and paused before accessing it.`
            : 'the approved function reached this folder and paused before accessing it.'}
        </p>
        <p className="font-mono text-meta text-ink-ghost">
          {onceOnly
            ? 'folder access for a call in another namespace lasts one call; the function resumes automatically.'
            : 'choose how long to allow access; the function resumes automatically.'}
        </p>
        {workingDir ? (
          <p className="font-mono text-meta text-ink-ghost">
            workspace: {workingDir} is always allowed.
          </p>
        ) : null}
      </div>

      <div
        className="flex items-center gap-2 flex-wrap"
        data-approval-actions=""
      >
        <Button
          data-iii-must-show="approval"
          onClick={() => void run('once')}
          disabled={disabled || !!submitting}
        >
          {submitting === 'once' ? 'allowing…' : 'allow once'}
        </Button>
        {onceOnly ? null : (
          <>
            <Button
              data-iii-must-show="approval"
              variant="secondary"
              onClick={() => void run('session')}
              disabled={disabled || !!submitting}
            >
              {submitting === 'session' ? 'allowing…' : 'allow this session'}
            </Button>
            <Button
              data-iii-must-show="approval"
              variant="secondary"
              onClick={() => setConfirmOpen(true)}
              disabled={disabled || !!submitting}
            >
              {submitting === 'always' ? 'allowing…' : 'always allow…'}
            </Button>
          </>
        )}
        <Button
          data-iii-must-show="approval"
          variant="secondary"
          onClick={() => void run('deny')}
          disabled={disabled || !!submitting}
        >
          {submitting === 'deny' ? 'denying…' : 'deny'}
        </Button>
        {submitting ? (
          <span className="font-mono text-xs text-ink-faint">
            access saved; resuming the function…
          </span>
        ) : null}
      </div>

      {submitError ? (
        <div className="font-mono text-xs text-warn">{submitError}</div>
      ) : null}

      {onManage ? (
        <Pressable
          onClick={onManage}
          className="self-start font-mono text-meta text-ink-faint hover:text-ink hover:underline underline-offset-2"
        >
          manage filesystem access…
        </Pressable>
      ) : null}

      <ConfirmDialog
        open={confirmOpen}
        onOpenChange={setConfirmOpen}
        title="Always allow this folder?"
        description={`${requestedRoot} joins the folders every conversation can use. Allow it for this session instead if you only need it for this task.`}
        confirmLabel="Always allow"
        tone="danger"
        onConfirm={() => {
          void run('always')
        }}
      />
    </div>
  )
}
