import {
  Button,
  type ConfigFormProps,
  type ExtensionIii,
  SettingsList,
  SettingsSection,
  Skeleton,
  StatusPanel,
} from '@iii-dev/console-ui'
import { useEffect, useRef } from 'react'
import { type Draft, ModelFields, TextField } from './fields'
import { KindCard } from './kinds'
import { useLive } from './live'
import { allKinds, automaticLabel } from './names'
import { ModelOrder } from './order'
import { Places } from './other-places'
import { defaultOf } from './value'

export function WritingForm({
  value,
  onChange,
  errors,
  schema,
  focusField,
  iii,
}: ConfigFormProps & { iii: ExtensionIii }) {
  const root = useRef<HTMLDivElement>(null)
  const live = useLive(iii)
  const linked = focusField?.[0]
  const reached = useRef<string>(undefined)
  // Again once the kinds are there, unless the field was found before.
  useEffect(() => {
    if (!linked || reached.current === linked) return
    const fields = root.current?.querySelectorAll<HTMLElement>('[data-field]') ?? []
    const field = [...fields].find((element) => element.dataset.field === linked)
    if (!field) return
    reached.current = linked
    field.scrollIntoView?.({ block: 'center' })
    field.focus({ preventScroll: true })
  }, [linked, live.loading])

  if (value !== null && (typeof value !== 'object' || Array.isArray(value))) {
    return <StatusPanel headline="These settings can't be shown here" detail="They were saved in another form." />
  }
  const draft: Draft = { value, onChange, errors, live }
  const kinds = allKinds(live.kinds.list, value)
  const problem = live.kinds.error ?? live.models.error ?? live.projects?.error
  return (
    <div ref={root} className="writing-ui-form">
      {problem ? (
        <StatusPanel
          variant="warn"
          headline="Some of this page couldn't be loaded"
          detail={`Your settings are kept. ${problem}`}
          action={
            <Button type="button" variant="ghost" size="sm" onClick={live.refresh}>
              Try again
            </Button>
          }
        />
      ) : null}
      <SettingsSection title="All texts">
        <SettingsList>
          <ModelFields
            {...draft}
            base={[]}
            description="Writes your titles, commit messages and other short texts. A small, quick model is enough."
            empty={{
              model: automaticLabel(live),
              thinking: { level: String(defaultOf(schema, 'thinking') ?? 'low') },
            }}
          />
          <TextField
            {...draft}
            label="Your style"
            path={['style']}
            description="How every text should sound."
            placeholder="Plain words, no exclamation marks"
          />
        </SettingsList>
      </SettingsSection>
      <SettingsSection
        title="Kinds of text"
        description="Open one to give it its own model or rules."
        data-field="kinds"
        tabIndex={-1}
      >
        {live.loading ? <Skeleton className="writing-ui-loading" /> : null}
        {/* Without the list, which of them run isn't known. */}
        {live.loading || live.kinds.error
          ? null
          : kinds.map((kind) => <KindCard key={kind.id} {...draft} kind={kind} base={[]} linked={linked} />)}
      </SettingsSection>
      {/* Before the first answer a project's settings would look like another place's. */}
      {live.loading ? null : (
        <Places
          {...draft}
          kinds={live.kinds.error ? [] : kinds}
          projects={live.projects && !live.projects.error ? live.projects.list : null}
        />
      )}
      <ModelOrder {...draft} standard={defaultOf(schema, 'fallback_models')} linked={linked} />
    </div>
  )
}
