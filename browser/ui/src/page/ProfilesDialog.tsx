/**
 * "Manage profiles": add, rename, clear and remove the browser's profiles, and
 * say which ones agents may use. Reached from the arrow beside "New tab" and
 * from the command palette.
 */

import {
  Button,
  ConfirmDialog,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  type ExtensionIii,
  IconButton,
  Input,
  Switch,
} from '@iii-dev/console-ui'
import { EllipsisVertical, Plus } from '@iii-workers/icons'
import { type KeyboardEvent, useRef, useState } from 'react'
import { clearAllBrowserData, errorMessage } from '../lib/browser'
import {
  type BrowserProfile,
  type BrowserProfileList,
  createBrowserProfile,
  newProfileName,
  openProfileToAgents,
  PROFILE_NAME_MAX_LENGTH,
  type ProfileTab,
  removeBrowserProfile,
  renameBrowserProfile,
  tabsOfProfile,
} from '../lib/profiles'

interface ProfilesDialogProps {
  iii: ExtensionIii
  open: boolean
  onOpenChange: (open: boolean) => void
  list: BrowserProfileList
  /** Something changed: read the profiles, and the tabs that show them, again. */
  onChanged: () => void
}

/** What a person is asked to confirm. The dialog keeps it while it closes. */
type Asked =
  | { what: 'clear'; profile: BrowserProfile }
  | { what: 'remove'; profile: BrowserProfile; tabs: ProfileTab[] }

const tabName = (tab: ProfileTab) => tab.title?.trim() || tab.url

/** The sentence that says what goes with the profile, its open tabs first. */
export function removalWarning(tabs: readonly ProfileTab[]): string {
  const deleted = "Its sign-ins and downloads are deleted. This can't be undone."
  if (tabs.length === 0) return `No tab is open in it. ${deleted}`
  const shown = tabs.slice(0, 5).map(tabName).join(', ')
  const more = tabs.length > 5 ? ` and ${tabs.length - 5} more` : ''
  return `${tabs.length === 1 ? 'This tab closes' : 'These tabs close'}: ${shown}${more}. ${deleted}`
}

/** Said when closing a profile to agents ended recordings; null when none did. */
export function recordingsNote(name: string, stopped: number): string | null {
  if (stopped === 0) return null
  const which = stopped === 1 ? 'A recording' : `${stopped} recordings`
  return `${which} in "${name}" stopped: an agent may have started ${stopped === 1 ? 'it' : 'them'}.`
}

/** What a key does to a name being typed. The Enter that ends the composition
 * of an input method belongs to it, and so does its Escape. */
export function nameKey(key: string, composing: boolean): 'save' | 'discard' | null {
  if (composing) return null
  if (key === 'Enter') return 'save'
  return key === 'Escape' ? 'discard' : null
}

export function ProfilesDialog({ iii, open, onOpenChange, list, onChanged }: ProfilesDialogProps) {
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const [note, setNote] = useState<string | null>(null)
  /** How many names of each profile were refused. */
  const [refusals, setRefusals] = useState<Readonly<Record<string, number>>>({})
  const [asked, setAsked] = useState<Asked | null>(null)
  const [asking, setAsking] = useState(false)

  /** One change at a time. A refused one says why and changes nothing. */
  const change = async (act: () => Promise<unknown>): Promise<boolean> => {
    setBusy(true)
    setProblem(null)
    setNote(null)
    let done = true
    try {
      await act()
    } catch (error) {
      setProblem(errorMessage(error))
      done = false
    }
    setBusy(false)
    onChanged()
    return done
  }
  const rename = async ({ id }: BrowserProfile, name: string) => {
    if (await change(() => renameBrowserProfile(iii, id, name))) return
    setRefusals((all) => ({ ...all, [id]: (all[id] ?? 0) + 1 }))
  }
  const setAgents = (profile: BrowserProfile, agents: boolean) =>
    change(async () => {
      const stopped = await openProfileToAgents(iii, profile.id, agents)
      setNote(recordingsNote(profile.name, stopped))
    })

  const ask = (next: Asked) => {
    setAsked(next)
    setAsking(true)
  }
  const askRemove = async (profile: BrowserProfile) => {
    setProblem(null)
    try {
      ask({ what: 'remove', profile, tabs: await tabsOfProfile(iii, profile.id) })
    } catch (error) {
      setProblem(errorMessage(error))
    }
  }
  // A refusal stays in the dialog that asked, with its reason.
  const confirmed = async () => {
    if (!asked) return
    const { what, profile } = asked
    const done: Promise<unknown> =
      what === 'remove'
        ? removeBrowserProfile(iii, profile.id)
        : clearAllBrowserData(iii, profile.id)
    await done.finally(onChanged)
  }

  const own = list.profiles.filter((profile) => !profile.default)
  const full = own.length >= list.limit
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="br-ui-profiles">
        <DialogTitle>Browser profiles</DialogTitle>
        <DialogDescription>
          Each profile has sign-ins of its own. A tab stays in the one it was opened in.
        </DialogDescription>
        <ul className="br-ui-profiles-list">
          {list.profiles.map((profile) => (
            <ProfileRow
              // A name the worker refused goes back to the one it has, in its
              // own row only: the others keep focus and what is typed in them.
              key={`${profile.id}:${profile.name}:${refusals[profile.id] ?? 0}`}
              profile={profile}
              disabled={busy}
              onRename={(name) => void rename(profile, name)}
              onAgents={(agents) => void setAgents(profile, agents)}
              onClear={() => ask({ what: 'clear', profile })}
              onRemove={() => void askRemove(profile)}
            />
          ))}
        </ul>
        {(problem ?? list.error) ? (
          <p className="br-ui-profiles-problem" role="alert">
            {problem ?? list.error}
          </p>
        ) : null}
        {note ? (
          <p className="br-ui-profiles-note" role="status">
            {note}
          </p>
        ) : null}
        <div className="br-ui-profiles-foot">
          <Button
            variant="ghost"
            size="sm"
            disabled={busy || full || list.error !== undefined}
            onClick={() =>
              void change(() => createBrowserProfile(iii, newProfileName(list.profiles)))
            }
          >
            <Plus size={16} aria-hidden />
            Add profile
          </Button>
          {full ? (
            <span className="br-ui-profiles-note">{list.limit} profiles is the most there can be.</span>
          ) : null}
        </div>
        <p className="br-ui-profiles-note">
          Agents, and workers that call for others, can't open tabs in a profile that agents may not
          use, act in its tabs or read them. A name is no proof of a person, so whatever can run{' '}
          <code>iii call</code> on the computer that runs iii, an agent with a shell too, can use every
          profile.
        </p>
        <ConfirmDialog
          open={asking}
          onOpenChange={setAsking}
          tone="danger"
          title={
            asked?.what === 'remove'
              ? `Remove "${asked.profile.name}"?`
              : `Clear the data of "${asked?.profile.name ?? ''}"?`
          }
          description={
            asked?.what === 'remove'
              ? removalWarning(asked.tabs)
              : `You'll be signed out of every site in this profile, and its downloads are deleted. ${
                  asked?.profile.default ? 'Incognito tabs close. ' : ''
                }The other profiles stay as they are.`
          }
          confirmLabel={asked?.what === 'remove' ? 'Remove profile and data' : 'Clear data'}
          busyLabel={asked?.what === 'remove' ? 'Removing' : 'Clearing'}
          onConfirm={confirmed}
        />
      </DialogContent>
    </Dialog>
  )
}

interface ProfileRowProps {
  profile: BrowserProfile
  disabled: boolean
  onRename: (name: string) => void
  onAgents: (agents: boolean) => void
  onClear: () => void
  onRemove: () => void
}

function ProfileRow({ profile, disabled, onRename, onAgents, onClear, onRemove }: ProfileRowProps) {
  const [draft, setDraft] = useState(profile.name)
  // Escape closes the dialog, which takes the focus and so ends the typing: that
  // is no wish to save.
  const discarded = useRef(false)
  const commit = () => {
    const name = draft.trim()
    if (discarded.current || !name || name === profile.name) setDraft(profile.name)
    else onRename(name)
    discarded.current = false
  }
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    const does = nameKey(event.key, event.nativeEvent.isComposing)
    if (does === 'discard') discarded.current = true
    if (does === 'save') event.currentTarget.blur()
  }
  return (
    <li className="br-ui-profile">
      {profile.default ? (
        <span className="br-ui-profile-name">{profile.name}</span>
      ) : (
        <Input
          value={draft}
          onChange={(next) => {
            discarded.current = false
            setDraft(next)
          }}
          maxLength={PROFILE_NAME_MAX_LENGTH}
          disabled={disabled}
          aria-label={`Rename ${profile.name}`}
          className="br-ui-profile-name"
          onBlur={commit}
          onKeyDown={onKeyDown}
        />
      )}
      <label className="br-ui-profile-agents">
        Agents may use it
        <Switch
          checked={profile.agents}
          disabled={disabled}
          aria-label={`Agents may use ${profile.name}`}
          onChange={(event) => onAgents(event.target.checked)}
        />
      </label>
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <IconButton label={`${profile.name} options`} tooltip={false} size="sm" disabled={disabled}>
            <EllipsisVertical size={16} aria-hidden />
          </IconButton>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="br-ui-menu">
          <DropdownMenuItem onSelect={onClear}>Clear data…</DropdownMenuItem>
          {profile.default ? null : (
            <DropdownMenuItem onSelect={onRemove}>Remove profile and data…</DropdownMenuItem>
          )}
        </DropdownMenuContent>
      </DropdownMenu>
    </li>
  )
}
