import {
  type Host,
  ShadcnButton,
  ShadcnDialog,
  ShadcnDialogContent,
  ShadcnDialogDescription,
  ShadcnDialogTitle,
} from '@iii-dev/console-ui'
import type { FormEvent } from 'react'
import { api, hasCode, type RemoteInfo } from '../shared'
import { asksName, Failed, TeamNameField, useAction, useTeamName } from './team-dialog'

/** `host[:port]` of an invite: what its team is known by here. */
const serverOf = (invite: string) => {
  try {
    return new URL(invite).host
  } catch {
    return ''
  }
}

const done = async () => undefined

/** The page before this one may have asked for a key, so the first Enter here is on nothing. */
const takeFocus = (title: HTMLElement | null) => title?.focus()

/**
 * What the link of an invite opens. Any page on the web can send a browser to this console with an invite of its own,
 * so nothing is joined before the person says so, here.
 */
export function JoinDialog({
  host,
  invite,
  remote,
  onClose,
  onJoined,
}: {
  host: Host
  invite: string
  remote: RemoteInfo | null | undefined
  onClose: () => void
  onJoined: () => void
}) {
  const { iii } = host
  const named = asksName(invite)
  /** Only an address: they come with an account. */
  const byAccount = !invite.includes('#')
  const { name, setName } = useTeamName(iii, named)
  const action = useAction(done)
  const server = serverOf(invite)
  const here = remote?.server === server && remote.code !== 'NOT_A_MEMBER'
  const other = remote && !here && remote.code !== 'NOT_A_MEMBER' ? remote : null
  const join = async () => {
    const joined = await action.run(async () => {
      await api.joinTeam(iii, { invite, ...(named ? { name: name.trim() } : {}), ...(other ? { switch: true } : {}) })
    })
    if (joined) onJoined()
  }
  return (
    <ShadcnDialog onOpenChange={(open) => (open || action.busy ? undefined : onClose())} open>
      <ShadcnDialogContent className="kb-dialog kb-team-dialog">
        <div className="kb-team-ask" ref={takeFocus} tabIndex={-1}>
          <ShadcnDialogTitle className="kb-dialog__title">
            {here ? 'You are on this team already' : 'Join this team?'}
          </ShadcnDialogTitle>
        </div>
        <ShadcnDialogDescription className="kb-team-part__text">
          {here
            ? `Its board is the one on ${remote.host}.`
            : `The ${byAccount ? 'link is to' : 'invite is from'} ${server || 'an unknown address'}.${byAccount ? ' You come in with your own account.' : ''} Join if you know who sent it: the team sees what you write on its board. The board of this machine stays yours, next to it.`}
        </ShadcnDialogDescription>
        {other ? (
          <p className="kb-team-part__text">
            The team board of {other.host} is open here now. Joining closes it; you can open it again without an invite.
          </p>
        ) : null}
        <Failed action={action} />
        {hasCode(action.error, 'SIGN_IN_REQUIRED') && host.panels ? (
          <ShadcnButton
            onClick={() => host.panels?.open({ pageId: 'iii-cloud' })}
            size="sm"
            type="button"
            variant="outline"
          >
            Sign in to iii cloud
          </ShadcnButton>
        ) : null}
        <form
          className="kb-team-form"
          onSubmit={(event: FormEvent) => {
            event.preventDefault()
            if (action.disabled || remote === undefined) return
            if (here) onJoined()
            else void join()
          }}
        >
          {named && !here ? <TeamNameField action={action} name={name} onName={setName} /> : null}
          <div className="kb-team-foot">
            <ShadcnButton
              disabled={remote === undefined || action.disabled || (named && !here && !name.trim())}
              size="sm"
              type="submit"
            >
              {here ? 'Open the board' : action.busy ? 'Joining…' : 'Join'}
            </ShadcnButton>
            <ShadcnButton disabled={action.busy} onClick={onClose} size="sm" type="button" variant="ghost">
              Not now
            </ShadcnButton>
          </div>
        </form>
      </ShadcnDialogContent>
    </ShadcnDialog>
  )
}
