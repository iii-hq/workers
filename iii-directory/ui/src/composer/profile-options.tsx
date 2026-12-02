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
import { ChevronDown } from 'lucide-react'
import { type ComponentType, Fragment, type ReactElement, useEffect, useState } from 'react'
import { TokenIcon } from '../page/agent-fields'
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
      <DropdownMenuTrigger className="dir-ui-po-trigger" disabled={p.disabled} aria-label={`Run settings for ${name}`}>
        <span className="dir-ui-po-ico" data-color={p.profile.color || undefined}>
          <TokenIcon token={p.profile.icon || 'agent'} />
        </span>
        <span className="dir-ui-po-name">{name}</span>
        {n > 0 ? <span className="dir-ui-po-count">{`${n} set`}</span> : null}
        <ChevronDown size={16} aria-hidden />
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
    useEffect(() => {
      if (!profileId) return
      let live = true
      void load(profileId).then((options) => {
        if (live) setState({ id: profileId, options }) // null on failure: no retry until the id changes
      })
      return () => {
        live = false
      }
    }, [profileId])
    const options = state && state.id === profileId ? state.options : null // never the previous profile's menu
    const disabled = props.locked ?? props.isStreaming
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
