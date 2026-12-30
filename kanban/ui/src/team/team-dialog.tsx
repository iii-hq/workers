import {
  type ExtensionIii,
  type Host,
  ShadcnButton,
  ShadcnDialog,
  ShadcnDialogContent,
  ShadcnDialogDescription,
  ShadcnDialogTitle,
  ShadcnInput,
  ShadcnSkeleton,
  ShadcnSwitch,
  StatusDot,
  useConfirm,
} from '@iii-dev/console-ui'
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import { Check, Copy, X } from '@iii-workers/icons'
import { type FormEvent, type ReactNode, useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { onBoard, subscribeChanges, useBoardFresh } from '../page-state'
import {
  announcePlanChange,
  api,
  CONFIG_EVENT,
  hasCode,
  type MadeInvite,
  type People,
  type Person,
  personName,
  plainError,
  type RemoteInfo,
  sentence,
} from '../shared'
import { Field, Notice } from '../ui/feedback'
import { IconAction } from '../ui/icon-action'
import type { Boards } from './boards'

const PEOPLE_AGAIN_MS = 4_000
const ADD_IDENTITY = 'iii call compose::add worker=identity'

export function CopyLine({ text, label, wrap }: { text: string; label: string; wrap?: boolean }) {
  const { state, copy } = useCopyFlash(text)
  return (
    <div className="kb-copy-line">
      <code className="kb-copy-line__text" data-wrap={wrap ? 'true' : undefined}>
        {text}
      </code>
      <ShadcnButton aria-label={label} onClick={() => copy()} size="sm" type="button" variant="outline">
        {state === 'copied' ? <Check size={16} /> : <Copy size={16} />}
        {state === 'copied' ? 'Copied' : state === 'failed' ? 'Copy failed' : 'Copy'}
      </ShadcnButton>
    </div>
  )
}

/** One thing at a time: what runs, what went wrong, and the read that follows. */
export function useAction(after: () => Promise<void>) {
  const fresh = useBoardFresh()
  const allowed = useRef(false)
  useLayoutEffect(() => {
    allowed.current = fresh
    return () => { allowed.current = false }
  }, [fresh])
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const run = async (work: () => Promise<void>): Promise<boolean> => {
    if (!allowed.current || busy) return false
    setBusy(true)
    setError(null)
    try {
      await work()
      await after()
      return true
    } catch (caught) {
      setError(caught)
      return false
    } finally {
      setBusy(false)
    }
  }
  return { busy, disabled: busy || !fresh, error, run, clear: () => setError(null) }
}

type Action = ReturnType<typeof useAction>

export function Failed({ action }: { action: Action }) {
  if (!action.error) return null
  // Said at the field it is about.
  if (hasCode(action.error, 'NAME_REFUSED')) return null
  const old = hasCode(action.error, 'OLD_IDENTITY_WORKER')
  if (old || hasCode(action.error, 'NO_IDENTITY_WORKER')) {
    return (
      <div className="kb-team-part" role="alert">
        <p className="kb-team-part__text">
          {old
            ? 'Invite links need a newer identity worker.'
            : 'A team needs the identity worker, which knows its people.'}{' '}
          Run this where your engine is, then try again:
        </p>
        <CopyLine label="Copy the command" text={ADD_IDENTITY} />
      </div>
    )
  }
  return (
    <Notice actionLabel="Dismiss" detail={plainError(action.error)} onAction={action.clear} title="That did not work" />
  )
}

function Part({ title, text, children }: { title: string; text?: ReactNode; children?: ReactNode }) {
  const id = useId()
  return (
    <section aria-labelledby={id} className="kb-team-part">
      <h3 className="kb-team-part__title" id={id}>
        {title}
      </h3>
      {text ? <p className="kb-team-part__text">{text}</p> : null}
      {children}
    </section>
  )
}

/** Whether whoever joins with this says their own name: the link for everybody, not an invite made for one person. */
export const asksName = (invite: string) => /(#|%23)idl_/.test(invite)

/** What the team will call you, for a link that does not say. This computer's user until you type. */
export function useTeamName(iii: ExtensionIii, wanted: boolean) {
  const [suggested, setSuggested] = useState('')
  const [typed, setTyped] = useState<string | null>(null)
  useEffect(() => {
    if (!wanted) return
    let cancelled = false
    void api.suggestedName(iii).then((name) => {
      if (!cancelled) setSuggested(name)
    })
    return () => {
      cancelled = true
    }
  }, [iii, wanted])
  return { name: typed ?? suggested, setName: setTyped }
}

export function TeamNameField({
  name,
  onName,
  action,
}: {
  name: string
  onName: (name: string) => void
  action: Action
}) {
  const id = useId()
  const refused = hasCode(action.error, 'NAME_REFUSED')
  return (
    <Field
      error={refused ? plainError(action.error) : null}
      hint="One word. It signs what you write and cannot change later."
      htmlFor={id}
      label="Your name on the team"
    >
      <ShadcnInput
        aria-invalid={refused || undefined}
        autoComplete="off"
        id={id}
        onChange={(event) => {
          onName(event.target.value)
          if (refused) action.clear()
        }}
        placeholder="ana"
        spellCheck={false}
        value={name}
      />
    </Field>
  )
}

/** Join: paste what the other person sent. A machine that is on a team already only picks it. */
function Join({
  iii,
  action,
  lost,
  onJoined,
}: {
  iii: ExtensionIii
  action: Action
  /** The server this machine was removed from: joining it again is what opens its board. */
  lost: string | undefined
  onJoined: () => void
}) {
  const [invite, setInvite] = useState('')
  const [servers, setServers] = useState<{ server: string; host?: string }[]>([])
  const id = useId()
  useEffect(() => {
    let cancelled = false
    void api.servers(iii).then((found) => {
      if (!cancelled) setServers(found)
    })
    return () => {
      cancelled = true
    }
  }, [iii])
  const known = servers.filter(({ server }) => server !== lost)
  const named = asksName(invite)
  const { name, setName } = useTeamName(iii, named)
  const ready = invite.trim() !== '' && (!named || name.trim() !== '')
  const join = (how: { invite: string; name?: string } | { server: string }) =>
    void action.run(async () => {
      await api.joinTeam(iii, how)
      onJoined()
    })
  return (
    <Part
      text="Open the link somebody on the team sent you, or paste it here. If the team knows your account, its address is enough. Your board here stays as it is."
      title="Join a team"
    >
      <form
        className="kb-team-form"
        onSubmit={(event: FormEvent) => {
          event.preventDefault()
          if (ready) join({ invite: invite.trim(), ...(named ? { name: name.trim() } : {}) })
        }}
      >
        <Field htmlFor={id} label="Invite">
          <ShadcnInput
            autoComplete="off"
            id={id}
            onChange={(event) => setInvite(event.target.value)}
            placeholder="https://…/#…"
            spellCheck={false}
            value={invite}
          />
        </Field>
        {named ? <TeamNameField action={action} name={name} onName={setName} /> : null}
        <ShadcnButton disabled={action.disabled || !ready} size="sm" type="submit">
          {action.busy ? 'Joining…' : 'Join'}
        </ShadcnButton>
      </form>
      {known.map(({ server, host: person }) => (
        <div className="kb-team-row" key={server}>
          <span className="kb-team-row__name">{person ? `${person}’s team` : server}</span>
          <span className="kb-team-row__hint">{server}</span>
          <ShadcnButton
            disabled={action.disabled}
            onClick={() => join({ server })}
            size="sm"
            type="button"
            variant="outline"
          >
            Open its board
          </ShadcnButton>
        </div>
      ))}
    </Part>
  )
}

/** Make the board of this machine the team's. */
function Open({ iii, action }: { iii: ExtensionIii; action: Action }) {
  // The team of this engine may be there already, set up for its chat.
  const [known, setKnown] = useState(false)
  useEffect(() => {
    let cancelled = false
    void api.hasTeam(iii).then((team) => {
      if (!cancelled) setKnown(team)
    })
    return () => {
      cancelled = true
    }
  }, [iii])
  const [name, setName] = useState('')
  const [url, setUrl] = useState('')
  const [first, second] = [useId(), useId()]
  const { confirm, dialog } = useConfirm()
  const open = async () => {
    const yes = await confirm({
      title: 'Open this board to the team?',
      description:
        'Everybody you invite sees and edits every ticket on it. Tickets numbered KAN-1 become TEAM-1; the old keys still find them.',
      confirmLabel: 'Open the board',
    })
    if (!yes) return
    await action.run(async () => {
      await api.setupTeam(iii, known ? {} : { name: name.trim(), url: url.trim() })
      announcePlanChange()
    })
  }
  const ready = known || (name.trim() !== '' && url.trim() !== '')
  return (
    <Part
      text={
        known
          ? 'You have a team on this engine. It cannot see this board yet.'
          : 'For a machine that is always on and that the others can reach. To keep your own tickets to yourself, do this on a server and join it from here.'
      }
      title="Share the board of this machine"
    >
      <form
        className="kb-team-form"
        onSubmit={(event: FormEvent) => {
          event.preventDefault()
          if (ready) void open()
        }}
      >
        {known ? null : (
          <>
            <Field htmlFor={first} hint="One word. It cannot change later." label="Your name on the team">
              <ShadcnInput
                autoComplete="off"
                id={first}
                onChange={(event) => setName(event.target.value)}
                placeholder="ana"
                value={name}
              />
            </Field>
            <Field htmlFor={second} hint="Where the others reach this engine, through its rbac-proxy." label="Address">
              <ShadcnInput
                autoComplete="off"
                id={second}
                onChange={(event) => setUrl(event.target.value)}
                placeholder="wss://team.example.com"
                spellCheck={false}
                value={url}
              />
            </Field>
          </>
        )}
        <ShadcnButton disabled={action.disabled || !ready} size="sm" type="submit" variant="outline">
          {action.busy ? 'Opening…' : 'Open the board'}
        </ShadcnButton>
      </form>
      {dialog}
    </Part>
  )
}

const role = (person: Person) =>
  person.host ? 'Has the board' : !person.active ? 'Left the team' : person.admin ? 'Admin' : ''

function Members({ iii, people, action }: { iii: ExtensionIii; people: People; action: Action }) {
  const { confirm, dialog } = useConfirm()
  const remove = async (person: Person) => {
    const yes = await confirm({
      title: `Remove ${personName(person)}?`,
      description:
        'Their machines lose this board and everything else the team shares on that engine, such as its chat. Invite links stop working too, since they may have one. What they wrote stays.',
      confirmLabel: 'Remove',
      tone: 'danger',
    })
    if (yes)
      await action.run(async () => {
        await api.removeMember(iii, person.name)
      })
  }
  return (
    <Part title="People">
      <ul className="kb-team-list">
        {people.people.map((person) => (
          <li className="kb-team-row" data-gone={person.active ? undefined : 'true'} key={person.id}>
            <StatusDot tone={person.connected ? 'ok' : 'ghost'} />
            <span className="kb-team-row__name">
              {personName(person)}
              {person.you ? ' (you)' : ''}
            </span>
            <span className="kb-team-row__hint">
              {[role(person), person.connected || !person.active ? '' : 'away'].filter(Boolean).join(' · ')}
            </span>
            {people.admin && person.active && !person.host && !person.you ? (
              <IconAction
                disabled={action.disabled}
                label={`Remove ${personName(person)}`}
                onClick={() => void remove(person)}
                size="icon-xs"
              >
                <X size={16} />
              </IconAction>
            ) : null}
          </li>
        ))}
        {people.invites.map((invite) => (
          <li className="kb-team-row" data-gone="true" key={invite.id}>
            <StatusDot tone="ghost" />
            <span className="kb-team-row__name">{invite.anyone ? 'Invite link' : invite.name}</span>
            <span className="kb-team-row__hint">
              {invite.anyone ? (invite.used ? `${invite.used} joined, open` : 'Open') : 'Invited,'} until{' '}
              {new Date(invite.expires_at).toLocaleDateString()}
            </span>
            <IconAction
              disabled={action.disabled}
              label={invite.anyone ? 'Turn off this invite link' : `Take back the invite for ${invite.name}`}
              onClick={() =>
                void action.run(async () => {
                  await api.removeMember(iii, invite.id)
                })
              }
              size="icon-xs"
            >
              <X size={16} />
            </IconAction>
          </li>
        ))}
      </ul>
      {dialog}
    </Part>
  )
}

/** What to send, once an invite is made. */
const WHERE_IT_OPENS =
  'It opens iii at localhost:3113 on the reader’s computer. In the iii app, or with iii somewhere else, they paste it in Kanban, under Team.'

/** `accounts`: the team also takes people by their account. */
function Made({ made, accounts }: { made: MadeInvite & { surprise?: boolean }; accounts: boolean }) {
  const { name, invite, link, surprise } = made
  return (
    <div className="kb-team-made" role="status">
      <p className="kb-team-part__text">
        {name
          ? `Send this to ${name}, privately: whoever opens it first is ${name}.`
          : 'Post this where only your team reads it: whoever has it can join.'}{' '}
        It is not shown again.
      </p>
      {surprise ? (
        <p className="kb-team-part__text">
          Somebody on the team has this name already. If you meant a new person, take the invite back under People and use
          another name.
        </p>
      ) : null}
      <CopyLine label="Copy the link" text={link || invite} wrap />
      {/* With a page of the team's own, that says it. */}
      {link?.startsWith('https://') ? null : <p className="kb-team-part__text">{WHERE_IT_OPENS}</p>}
      {accounts && !link?.startsWith('https://') ? (
        <p className="kb-team-part__text">
          An address of iii cloud turns invites away: it lets in accounts only. Give the server an{' '}
          <code>invite_door</code> in the settings of its identity worker first.
        </p>
      ) : null}
    </div>
  )
}

function InviteForm({ iii, people, action }: { iii: ExtensionIii; people: People; action: Action }) {
  const you = people.people.find((person) => person.you)
  const [byName, setByName] = useState(false)
  const [name, setName] = useState('')
  const [admin, setAdmin] = useState(false)
  const [made, setMade] = useState<(MadeInvite & { surprise?: boolean }) | null>(null)
  const id = useId()
  /** Whose name was typed: the invite would let its reader in as them. */
  const named = (who: string) =>
    people.people.find((person) => !person.host && person.name.toLowerCase() === who.trim().toLowerCase())
  const taken = named(name)
  const invite = (who?: string, asAdmin = false) =>
    void action.run(async () => {
      const answer = await api.invite(iii, who ? { name: who, admin: asAdmin } : {})
      setMade({ ...answer, surprise: Boolean(who) && answer.existing && !named(who ?? '') })
      setName('')
      setAdmin(false)
    })
  const accounts = Boolean(people.team_link)
  const byAccount = people.team_link ? (
    <Part
      text={`One link for everybody who has an account on that server, with no secret in it: they open it, press Join and are on this board. ${WHERE_IT_OPENS}`}
      title="Team link"
    >
      <CopyLine label="Copy the team link" text={people.team_link} wrap />
    </Part>
  ) : null
  if (!people.admin) {
    return (
      <>
        {byAccount}
        {you ? (
          <Part text="It works once, for a week, and the other machine is you on this team." title="Your machines">
            <ShadcnButton
              disabled={action.disabled}
              onClick={() => invite(you.name)}
              size="sm"
              type="button"
              variant="outline"
            >
              Invite another machine of yours
            </ShadcnButton>
            {made ? <Made accounts={accounts} made={made} /> : null}
          </Part>
        ) : null}
      </>
    )
  }
  return (
    <>
    {byAccount}
    <Part
      text={
        accounts
          ? 'For people without such an account: whoever has the link can join, for a week or until you turn it off.'
          : 'One link for everybody: they open it, press Join and are on this board and in everything else the team shares on that engine, such as its chat. It works for a week, or until you turn it off.'
      }
      title="Invite"
    >
      <div className="kb-team-foot">
        <ShadcnButton
          disabled={action.disabled}
          onClick={() => invite()}
          size="sm"
          type="button"
          variant={accounts ? 'outline' : 'default'}
        >
          Create an invite link
        </ShadcnButton>
        <ShadcnButton
          aria-expanded={byName}
          onClick={() => setByName((shown) => !shown)}
          size="sm"
          type="button"
          variant="ghost"
        >
          Invite one person by name
        </ShadcnButton>
      </div>
      {byName ? (
        <form
          className="kb-team-form"
          onSubmit={(event: FormEvent) => {
            event.preventDefault()
            if (name.trim()) invite(name.trim(), admin)
          }}
        >
          <Field
            hint={
              taken
                ? `${personName(taken)} ${taken.active ? 'is on the team already' : 'was on the team'}: whoever uses this invite is them. Somebody new needs another name.`
                : 'For an admin, or for one more machine of somebody. It works once.'
            }
            htmlFor={id}
            label="Name"
          >
            <ShadcnInput
              autoComplete="off"
              id={id}
              onChange={(event) => setName(event.target.value)}
              placeholder="bruno"
              value={name}
            />
          </Field>
          <label className="kb-team-check">
            <ShadcnSwitch checked={admin} onCheckedChange={setAdmin} />
            Can invite and remove people
          </label>
          <ShadcnButton disabled={action.disabled || !name.trim()} size="sm" type="submit" variant="outline">
            {!taken
              ? 'Make an invite'
              : taken.active
                ? `Invite one more machine of ${personName(taken)}`
                : `Invite ${personName(taken)} back`}
          </ShadcnButton>
        </form>
      ) : null}
      {made ? <Made accounts={accounts} made={made} /> : null}
    </Part>
    </>
  )
}

/** The two boards number their tickets alike: this one gets another prefix. */
function OtherPrefix({ iii, action }: { iii: ExtensionIii; action: Action }) {
  const [prefix, setPrefix] = useState('')
  const id = useId()
  return (
    <Part
      text="Both boards number their tickets alike, so a key would not say which one it is on. Give this machine’s tickets another prefix; their old keys still find them."
      title="Pick another prefix"
    >
      <form
        className="kb-team-form"
        onSubmit={(event: FormEvent) => {
          event.preventDefault()
          void action.run(async () => {
            await api.rekey(iii, prefix)
            announcePlanChange()
          })
        }}
      >
        <Field htmlFor={id} hint={prefix ? `The next ticket is ${prefix}-1 or later.` : undefined} label="Prefix">
          <ShadcnInput
            autoComplete="off"
            id={id}
            onChange={(event) => setPrefix(event.target.value.toUpperCase().replace(/[^A-Z0-9]/g, ''))}
            placeholder="MINE"
            value={prefix}
          />
        </Field>
        <ShadcnButton disabled={action.disabled || !prefix} size="sm" type="submit">
          {action.busy ? 'Renaming…' : 'Rename my tickets'}
        </ShadcnButton>
      </form>
    </Part>
  )
}

/** The team board this machine opened: how it is, and the way out. */
function Opened({
  iii,
  remote,
  action,
  onLeft,
}: {
  iii: ExtensionIii
  remote: RemoteInfo
  action: Action
  onLeft: () => void
}) {
  const { confirm, dialog } = useConfirm()
  const leave = async () => {
    const yes = await confirm({
      title: 'Close the team board here?',
      description: 'What you wrote stays on it. You stay on the team, and can open the board again without an invite.',
      confirmLabel: 'Close it',
    })
    if (yes)
      await action.run(async () => {
        await api.leaveTeam(iii)
        onLeft()
      })
  }
  return (
    <Part title="Team board">
      <div className="kb-team-row">
        <StatusDot tone={remote.connected ? 'ok' : 'alert'} />
        <span className="kb-team-row__name">{remote.host}</span>
        <span className="kb-team-row__hint">
          {remote.connected ? `You are ${remote.user}` : remote.error ? 'Not available' : 'Connecting…'}
        </span>
        <ShadcnButton disabled={action.disabled} onClick={() => void leave()} size="sm" type="button" variant="outline">
          Close board
        </ShadcnButton>
      </div>
      {remote.error ? <p className="kb-team-part__text">{sentence(remote.error)}</p> : null}
      {dialog}
    </Part>
  )
}

/**
 * Everything about working with others, in one place: joining a team, sharing this machine's board, who is on it.
 * It shows what fits: a machine that did neither yet sees the two ways in.
 */
export function TeamDialog({
  host,
  boards,
  open,
  onOpenChange,
}: {
  /** Not of one board: this is about both. */
  host: Host
  boards: Boards
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const { which, remote, change } = boards
  const { iii } = host
  const connected = Boolean(remote?.connected)
  const removed = remote?.code === 'NOT_A_MEMBER'
  // Whose people: the board on screen's or, when only you are on that one, your team's.
  const [found, setFound] = useState<{ people: People; iii: ExtensionIii; of: 'local' | 'team' } | null>(null)
  const [readError, setReadError] = useState<unknown>(null)
  const read = useCallback(async () => {
    const there = onBoard(iii, 'team')
    const asked = which === 'team' ? there : onBoard(iii, 'local')
    // What is on the page stays while the server is away: an invite just made is not shown again.
    if (asked === there && !connected) return setFound((now) => (now?.of === 'team' && !removed ? now : null))
    try {
      const people = await api.people(asked)
      setFound(
        !people.team && connected
          ? { people: await api.people(there), iii: there, of: 'team' }
          : { people, iii: asked, of: which },
      )
      setReadError(null)
    } catch (caught) {
      setReadError(caught)
    }
  }, [iii, which, connected, removed])
  const action = useAction(read)
  useEffect(() => {
    if (!open) return
    void read()
    // Who is connected is in no event, and whoever shared a link watches people come.
    const again = setInterval(() => void read(), PEOPLE_AGAIN_MS)
    const stop = subscribeChanges(iii, (event) => {
      if (event?.event === CONFIG_EVENT) void read()
    })
    return () => {
      clearInterval(again)
      stop()
    }
  }, [open, iii, read])

  const people = found?.people
  return (
    <ShadcnDialog onOpenChange={onOpenChange} open={open}>
      <ShadcnDialogContent className="kb-dialog kb-team-dialog">
        <ShadcnDialogTitle className="kb-dialog__title">Team</ShadcnDialogTitle>
        <ShadcnDialogDescription className="kb-team-part__text">
          {remote
            ? 'The board your team works on, next to the one on this machine. Your agents use the one on this machine unless a ticket is on the team’s.'
            : people?.team
              ? 'Your team works on this board. It is on this machine.'
              : 'Work on one board with other people.'}
        </ShadcnDialogDescription>
        <Failed action={action} />
        {remote ? <Opened action={action} iii={iii} onLeft={() => change('local')} remote={remote} /> : null}
        {(remote === null && people && !people.team) || remote?.code === 'NOT_A_MEMBER' ? (
          // Connected or not, its page says how it is and what is missing.
          <Join action={action} iii={iii} lost={remote?.server} onJoined={() => change('team')} />
        ) : null}
        {remote?.code === 'KEY_PREFIX_TAKEN' ? <OtherPrefix action={action} iii={iii} /> : null}
        {which === 'team' && !connected && !found ? null : readError && !found ? (
          <Notice
            actionLabel="Retry"
            detail={plainError(readError)}
            onAction={() => void read()}
            title="The people could not be read"
          />
        ) : !found ? (
          <ShadcnSkeleton className="kb-team-dialog__sk" />
        ) : found.people.team ? (
          <>
            <Members action={action} iii={found.iii} people={found.people} />
            <InviteForm action={action} iii={found.iii} people={found.people} />
          </>
        ) : remote ? null : (
          <Open action={action} iii={iii} />
        )}
      </ShadcnDialogContent>
    </ShadcnDialog>
  )
}
