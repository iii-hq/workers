import { Button, Input, Select, Selector, SettingsField, SettingsList, SettingsSection } from '@iii-dev/console-ui'
import { type RefObject, useEffect, useId, useRef, useState } from 'react'
import { type Draft, Fold, ModelFields, TextField } from './fields'
import { KindCard } from './kinds'
import type { Kind, Project } from './live'
import { asSaved, PLACE_KINDS, type Place, type PlaceKind, placeOf, scopeFor, scopeOf } from './places'
import { AS_USUAL } from './rules'
import { StyleLists } from './style-lists'
import { asObject, at, errorAt, put, textAt } from './value'

const SCOPES = 'scopes'

/** What is different in a chat project, and in a repository, a channel or an account. */
export function Places({
  kinds,
  projects,
  ...draft
}: Draft & {
  kinds: Kind[]
  /** `null` when they aren't known: without a harness, or while it doesn't answer. */
  projects: Project[] | null
}) {
  const saved = Object.keys(asObject(at(draft.value, [SCOPES])))
  // Nothing is saved for a place without a setting, so its card would
  // disappear while the only one is being changed.
  const [kept, setKept] = useState<readonly string[]>([])
  // Counted, so that a place that is there already opens and takes the focus again.
  const [picked, setPicked] = useState({ scope: '', times: 0 })
  const keep = (scope: string) => setKept((scopes) => (scopes.includes(scope) ? scopes : [...scopes, scope]))
  const open = [...new Set([...saved, ...kept])]
  const isProject = (scope: string) => projects?.some((project) => scopeOf(project) === scope) ?? false
  const inProjects = (projects ?? []).map(scopeOf).filter((scope) => open.includes(scope))
  // Without the list, a project can't be told from one that is gone.
  const elsewhere = open.filter((scope) => !isProject(scope) && (projects !== null || !scope.startsWith('project:')))
  const free = (projects ?? []).filter((project) => !open.includes(scopeOf(project)))

  const add = (named: string) => {
    const scope = asSaved(named, open)
    setPicked(({ times }) => ({ scope, times: times + 1 }))
    keep(scope)
  }
  const card = (scope: string, section: RefObject<HTMLElement | null>) => (
    <PlaceCard
      key={picked.scope === scope ? `${scope} ${picked.times}` : scope}
      {...draft}
      onChange={(next) => {
        keep(scope)
        draft.onChange(next)
      }}
      kinds={kinds}
      place={placeOf(scope, projects ?? [])}
      isPicked={picked.scope === scope}
      onRemove={() => {
        setKept((scopes) => scopes.filter((other) => other !== scope))
        draft.onChange(put(draft.value, [SCOPES, scope], undefined))
        // The pressed button goes too; the section keeps the focus.
        section.current?.focus()
      }}
    />
  )
  const projectSection = useRef<HTMLElement>(null)
  const placeSection = useRef<HTMLElement>(null)

  return (
    <>
      {projects ? (
        <SettingsSection
          ref={projectSection}
          title="Different in a project"
          description="What you change here counts only for texts of that project."
          data-field={SCOPES}
          tabIndex={-1}
        >
          {inProjects.map((scope) => card(scope, projectSection))}
          {free.length > 0 ? (
            <Selector
              aria-label="Add a project"
              placeholder="Add a project"
              searchPlaceholder="Find a project"
              value={undefined}
              options={free.map((project) => ({ value: scopeOf(project), label: project.name }))}
              onChange={add}
            />
          ) : null}
          {projects.length === 0 ? <p className="llmr-txt-quiet">You have no chat projects yet.</p> : null}
        </SettingsSection>
      ) : null}
      <SettingsSection
        ref={placeSection}
        title="Different in another place"
        description="Such as a repository, a channel or an account. It wins over the project's settings."
        tabIndex={-1}
      >
        {elsewhere.map((scope) => card(scope, placeSection))}
        <AddPlace onAdd={add} />
      </SettingsSection>
    </>
  )
}

function AddPlace({ onAdd }: { onAdd(scope: string): void }) {
  const [kind, setKind] = useState<PlaceKind>('repo')
  const [typed, setTyped] = useState('')
  const [isWrong, setIsWrong] = useState(false)
  const field = useId()
  const example = PLACE_KINDS.find(({ value }) => value === kind)?.example
  const submit = () => {
    const scope = scopeFor(kind, typed)
    setIsWrong(scope === null)
    if (scope === null) return
    setTyped('')
    onAdd(scope)
  }
  return (
    <SettingsField
      label="Add a place"
      field={field}
      layout="stacked"
      controlSize="full"
      error={isWrong ? `Type its name, such as ${example}.` : undefined}
      renderControl={(props) => (
        <div className="llmr-txt-add">
          <Select aria-label="What it is" value={kind} options={PLACE_KINDS} onChange={setKind} />
          <Input
            {...props}
            placeholder={example}
            value={typed}
            onChange={(text) => {
              setTyped(text)
              setIsWrong(false)
            }}
            onKeyDown={(event) => {
              // Enter would save the settings, without this place.
              if (event.key !== 'Enter' || event.nativeEvent.isComposing) return
              event.preventDefault()
              submit()
            }}
          />
          <Button type="button" variant="secondary" onClick={submit}>
            Add
          </Button>
        </div>
      )}
    />
  )
}

function PlaceCard({
  kinds,
  place,
  isPicked,
  onRemove,
  ...draft
}: Draft & { kinds: Kind[]; place: Place; isPicked: boolean; onRemove(): void }) {
  const base = [SCOPES, place.scope]
  const card = useRef<HTMLDivElement>(null)
  // A picked card is a new one, see its key.
  useEffect(() => {
    if (isPicked) card.current?.querySelector('button')?.focus()
  }, [isPicked])
  return (
    <div ref={card}>
      <Fold
        title={place.name}
        note={place.what ?? undefined}
        startOpen={isPicked}
        wrong={errorAt(draft.errors, base) !== undefined}
      >
        {() => (
          <>
            <SettingsList className="llmr-txt-inner">
              <ModelFields {...draft} base={base} empty={{ model: AS_USUAL, thinking: { label: AS_USUAL } }} />
              <TextField
                {...draft}
                label="Your style"
                path={[...base, 'style']}
                description="Replaces your usual style here."
                whenEmpty={textAt(draft.value, ['style'])}
              />
              <StyleLists {...draft} base={base} />
            </SettingsList>
            <div className="llmr-txt-nested">
              {kinds.map((kind) => (
                <KindCard key={kind.id} {...draft} kind={kind} base={base} />
              ))}
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="llmr-txt-remove"
                aria-label={`Remove what is different in ${place.name}`}
                onClick={onRemove}
              >
                Remove what is different here
              </Button>
            </div>
          </>
        )}
      </Fold>
    </div>
  )
}
