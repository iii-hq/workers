/** The settings for titles and other short texts: the block `writing` of the router's entry, and `small_models`. */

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
import { ModelOrder, ORDER } from './order'
import { Places } from './other-places'
import { StyleLists } from './style-lists'
import { at, defaultOf, errorsIn, exampleOf, put, schemaOf } from './value'

/** Where the settings for texts are in the router's entry. */
const WRITING = 'writing'

/** The field of this part that a link into the settings asks for. */
export function linkedField(focusField: ConfigFormProps['focusField']): string | undefined {
  const [first, second] = focusField ?? []
  if (first === ORDER) return ORDER
  return first === WRITING ? (second ?? 'model') : undefined
}

export function WritingSections({
  value: entry,
  onChange: onEntry,
  errors,
  schema,
  focusField,
  iii,
}: Pick<ConfigFormProps, 'value' | 'onChange' | 'errors' | 'schema' | 'focusField'> & { iii: ExtensionIii }) {
  const root = useRef<HTMLDivElement>(null)
  const live = useLive(iii)
  const linked = linkedField(focusField)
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

  const value = at(entry, [WRITING]) ?? {}
  if (typeof value !== 'object' || Array.isArray(value)) {
    return (
      <StatusPanel headline="The settings for texts can't be shown here" detail="They were saved in another form." />
    )
  }
  const draft: Draft = {
    value,
    onChange: (next) => onEntry(put(entry, [WRITING], Object.keys(next).length > 0 ? next : undefined)),
    errors: errorsIn(errors, WRITING),
    live,
  }
  const kinds = allKinds(live.kinds.list, value)
  const problem = live.kinds.error ?? live.models.error ?? live.projects?.error
  return (
    <div ref={root} className="llmr-txt-form">
      <SettingsSection
        title="Titles and short texts"
        description="What iii writes for you beside your chats, such as titles and commit messages."
      >
        {problem ? (
          <StatusPanel
            variant="warn"
            headline="Some of this part couldn't be loaded"
            detail={`Your settings are kept. ${problem}`}
            action={
              <Button type="button" variant="ghost" size="sm" onClick={live.refresh}>
                Try again
              </Button>
            }
          />
        ) : null}
        <SettingsList>
          <ModelFields
            {...draft}
            base={[]}
            description="A small, quick model is enough."
            asked={live.chosenModel}
            empty={{
              model: automaticLabel(live),
              thinking: { level: String(defaultOf(schemaOf(schema, WRITING), 'thinking') ?? 'low') },
            }}
          />
          <TextField
            {...draft}
            label="Your style"
            path={['style']}
            description="How every text should sound."
            placeholder="Plain words, no exclamation marks"
          />
          <StyleLists {...draft} base={[]} />
        </SettingsList>
      </SettingsSection>
      <SettingsSection
        title="Kinds of text"
        description="Open one to give it its own model or rules."
        data-field="kinds"
        tabIndex={-1}
      >
        {live.loading ? <Skeleton className="llmr-txt-loading" /> : null}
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
      <ModelOrder
        value={entry}
        onChange={onEntry}
        errors={errors}
        live={live}
        standard={exampleOf(schema, ORDER)}
        linked={linked}
      />
    </div>
  )
}
