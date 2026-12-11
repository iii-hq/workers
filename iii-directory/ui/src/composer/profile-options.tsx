/**
 * The composer control for a profile's run settings: one menu with a radio
 * group per frontmatter option, writing the picks to session metadata
 * `profile_args`. It renders `null` for a profile without options, so the
 * console hides its unlabeled row.
 */
import {
  type ComposerControlProps,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  type Host,
} from '@iii-dev/console-ui'
import { Settings } from '@iii-workers/icons'
import { type ComponentType, Fragment, type ReactElement, useEffect, useRef, useState } from 'react'
import {
  type ActiveProfile,
  activeProfile,
  createOptionsLoader,
  DEFAULT_PICK,
  type ProfileOption,
  picksOf,
  prunedArgs,
  withPick,
} from './model'

export function ProfileOptionsMenu(p: {
  profile: ActiveProfile
  options: readonly ProfileOption[]
  picks: Record<string, string>
  disabled: boolean
  onPick(key: string, value: string | null): void
}): ReactElement | null {
  if (p.options.length === 0) return null
  const name = p.profile.name || p.profile.id
  const n = Object.keys(p.picks).length
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        className="dir-ui-po-trigger"
        disabled={p.disabled}
        aria-label={n > 0 ? `Run settings for ${name}, ${n} set` : `Run settings for ${name}`}
        title="Run settings"
      >
        <Settings size={16} aria-hidden />
        {n > 0 ? <span className="dir-ui-po-count">{n}</span> : null}
      </DropdownMenuTrigger>
      <DropdownMenuContent side="top" align="start">
        {p.options.map((o, i) => {
          const current = p.picks[o.key] ?? DEFAULT_PICK
          return (
            <Fragment key={o.key}>
              {i > 0 ? <DropdownMenuSeparator /> : null}
              <DropdownMenuRadioGroup
                value={current}
                // Base UI fires this for the already-checked row too; re-picking it must write nothing.
                onValueChange={(v) => {
                  if (v !== current) p.onPick(o.key, v === DEFAULT_PICK ? null : v)
                }}
              >
                <DropdownMenuLabel>{o.label}</DropdownMenuLabel>
                <DropdownMenuRadioItem value={DEFAULT_PICK}>
                  Default
                  {o.default_help ? <span className="dir-ui-po-help">{o.default_help}</span> : null}
                </DropdownMenuRadioItem>
                {o.choices.map((c) => (
                  <DropdownMenuRadioItem key={c.value} value={c.value}>
                    {c.label}
                    {c.help ? <span className="dir-ui-po-help">{c.help}</span> : null}
                  </DropdownMenuRadioItem>
                ))}
              </DropdownMenuRadioGroup>
            </Fragment>
          )
        })}
        <p className="dir-ui-po-foot">Applies when your next message starts a goal. A run already going keeps its settings.</p>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

export function createProfileOptionsControl(host: Pick<Host, 'iii'>): ComponentType<ComposerControlProps> {
  const load = createOptionsLoader(host)
  return function ProfileOptionsControl(props: ComposerControlProps) {
    const profile = activeProfile(props)
    const profileId = profile?.id // effects key on the id string: the metadata fallback builds a new object each render
    const [state, setState] = useState<{ id: string; options: ProfileOption[] | null } | null>(null)
    const disabled = props.locked ?? props.isStreaming
    const { sessionId } = props
    // The profile and chat of the last read that worked. A chat switch reads again, so an edited
    // profile shows; a turn starting or ending repeats only a failed read (null; [] is no options).
    const readFor = useRef<string | null>(null)
    useEffect(() => {
      if (!profileId) return
      const key = `${profileId}\n${sessionId}`
      if (readFor.current === key) return
      let live = true
      void load(profileId).then((options) => {
        if (!live) return
        setState({ id: profileId, options })
        readFor.current = options ? key : null
      })
      return () => {
        live = false
      }
    }, [profileId, sessionId, disabled])
    const options = state && state.id === profileId ? state.options : null // never the previous profile's menu
    const { metadata, setMetadata } = props
    useEffect(() => {
      if (!profileId || !options || disabled) return // no write mid-run
      const next = prunedArgs(metadata, profileId, options)
      if (next) setMetadata({ profile_args: next })
    }, [profileId, options, disabled, metadata, setMetadata])
    if (!profile || !profileId || !options) return null
    return (
      <ProfileOptionsMenu
        profile={profile}
        options={options}
        picks={picksOf(metadata, profileId, options)}
        disabled={disabled}
        onPick={(key, value) => setMetadata({ profile_args: withPick(metadata, profileId, key, value) })}
      />
    )
  }
}
