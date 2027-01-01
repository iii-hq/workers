import { GitPullRequest, Link } from '@iii-workers/icons'
import { type FormEvent, useEffect, useId, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { Dialog } from '@/components/shadcn/dialog'
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from '@/components/shadcn/input-group'
import {
  type GhPullRequest,
  type PullRequestRef,
  parsePullRequestUrl,
  prState,
} from '@/lib/chat-aside'
import {
  linkErrorText,
  linkItem,
  readLinkInput,
  STATE_LABEL,
} from '@/lib/linked-items'
import {
  ChatSheetActions,
  ChatSheetBody,
  ChatSheetContent,
  ChatSheetHeader,
  useActionSize,
} from './ChatSheet'

/** Reads a pull request for the preview; null when it can't be read. */
export type ReadPullRequest = (
  pr: PullRequestRef,
) => Promise<GhPullRequest | null>

/** Typing an address names a new number with every key: ask once it settles. */
const SETTLE_MS = 300

/**
 * The pull request an address names: `acme/shop #482` at once, its title and
 * state when GitHub answers. Another service's item has no preview.
 */
function Preview({
  url,
  readPullRequest,
}: {
  url: string
  readPullRequest: ReadPullRequest
}) {
  const [answer, setAnswer] = useState<{
    url: string
    pr: GhPullRequest
  } | null>(null)
  useEffect(() => {
    const ref = parsePullRequestUrl(url)
    if (!ref) return
    let alive = true
    const timer = window.setTimeout(() => {
      void readPullRequest(ref)
        .catch(() => null)
        .then((pr) => alive && pr && setAnswer({ url, pr }))
    }, SETTLE_MS)
    return () => {
      alive = false
      window.clearTimeout(timer)
    }
  }, [url, readPullRequest])
  const ref = parsePullRequestUrl(url)
  if (!ref) return null
  const pr = answer?.url === url ? answer.pr : null
  const state = pr && prState(pr)
  return (
    <div className="flex min-w-0 items-center gap-3 rounded-xl border border-edge bg-card px-3 py-2.5">
      <GitPullRequest
        aria-hidden
        className="size-4.5 shrink-0 text-ink-faint"
      />
      <div className="min-w-0 flex-1">
        {pr ? <p className="truncate text-base leading-5">{pr.title}</p> : null}
        <p className="truncate font-mono text-xs text-ink-faint">
          {ref.repo} #{ref.number}
        </p>
      </div>
      {state ? (
        <span className="shrink-0 text-body text-ink-faint">
          {STATE_LABEL[state]}
        </span>
      ) : null}
    </div>
  )
}

/** "Link a pull request or issue": one address, linked to this chat. */
export function LinkItemDialog({
  sessionId,
  repo,
  readPullRequest,
  onClose,
}: {
  sessionId: string
  /** The folder's GitHub repository: a bare number is a pull request of it. */
  repo: string | null
  /** Absent where `gh` can't run: no preview. */
  readPullRequest?: ReadPullRequest
  onClose: () => void
}) {
  const [typed, setTyped] = useState('')
  const [failure, setFailure] = useState<string | null>(null)
  const [linking, setLinking] = useState(false)
  const errorId = useId()
  const inputRef = useRef<HTMLInputElement>(null)
  const actionSize = useActionSize()
  const input = readLinkInput(typed, repo)
  const url = input && 'url' in input ? input.url : null
  const error = input && 'error' in input ? input.error : failure

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!url || linking) return
    setLinking(true)
    setFailure(null)
    try {
      await linkItem(sessionId, url)
      onClose()
    } catch (reason) {
      setFailure(linkErrorText(reason))
      setLinking(false)
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !linking && onClose()}>
      <ChatSheetContent width="sm" initialFocus={inputRef}>
        <form
          className="flex min-h-0 min-w-0 flex-col"
          onSubmit={(event) => void submit(event)}
          noValidate
        >
          <ChatSheetHeader
            title="Link a pull request or issue"
            subtitle={
              repo ? (
                <>
                  Paste its address, or type the number of a pull request in{' '}
                  <span className="font-mono text-ink">{repo}</span>.
                </>
              ) : (
                'Paste its address.'
              )
            }
          />
          <ChatSheetBody>
            {/* Room for the focus ring: the body clips what it scrolls. */}
            <div className="p-0.75">
              <InputGroup className="h-control-touch">
                <InputGroupAddon>
                  <Link aria-hidden />
                </InputGroupAddon>
                <InputGroupInput
                  ref={inputRef}
                  aria-label="Address"
                  aria-invalid={error ? true : undefined}
                  aria-describedby={error ? errorId : undefined}
                  placeholder="https://github.com/acme/shop/issues/7"
                  value={typed}
                  readOnly={linking}
                  onChange={(event) => {
                    setTyped(event.target.value)
                    setFailure(null)
                  }}
                />
              </InputGroup>
            </div>
            {url && readPullRequest ? (
              <Preview url={url} readPullRequest={readPullRequest} />
            ) : null}
            {error ? (
              <p
                id={errorId}
                role="alert"
                className="text-body text-alert-strong"
              >
                {error}
              </p>
            ) : null}
          </ChatSheetBody>
          <ChatSheetActions>
            <Button
              type="button"
              variant="secondary"
              size={actionSize}
              disabled={linking}
              onClick={onClose}
            >
              Cancel
            </Button>
            <Button type="submit" size={actionSize} disabled={!url || linking}>
              {linking ? 'Linking…' : 'Link'}
            </Button>
          </ChatSheetActions>
        </form>
      </ChatSheetContent>
    </Dialog>
  )
}
