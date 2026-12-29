/**
 * The board filters (design §2, §8.2): the text, when, and chips with their
 * counts for assignee, priority, labels, project and release, applied as
 * they change. The first filter reads the whole board, so the counts and the
 * lanes see every card.
 */

import {
  Button,
  Chip,
  Column,
  createMemo,
  createSignal,
  For,
  type Hue,
  iii,
  onCleanup,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  Spinner,
  StatusPanel,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import type { Project } from '../api'
import { personOf } from '../derived'
import {
  activeCount,
  allLabels,
  EMPTY_FILTERS,
  type FacetKey,
  type Filters,
  facetCounts,
  matcher,
  toggled,
  UPDATED_WINDOWS,
} from '../filters'
import { plural, priorityLabel, projectHue } from '../format'
import {
  agents,
  boardRows,
  complete,
  filters,
  loadError,
  matchContext,
  meta,
  milestones,
  needWhole,
  online,
  projectOf,
  projects,
  readAll,
  readingAll,
  releases,
  setFilters,
} from '../state'

/** Labels shown before "Show all". */
const LABELS_SHOWN = 30

interface Option {
  value: string
  label: string
  hue?: Hue
}

export function FiltersPage() {
  // The counts need every card while the page is open (after Clear all, the board pages again).
  needWhole('filters', true)
  onCleanup(() => needWhole('filters', false))
  readAll()
  const [text, setText] = createSignal(filters().q)
  const [allLabelsShown, setAllLabelsShown] = createSignal(false)
  let timer: number | undefined

  const update = (patch: Partial<Filters>) => setFilters({ ...filters(), ...patch })
  const search = () => {
    clearTimeout(timer)
    timer = undefined
    update({ q: text() })
  }
  const typed = (value: string) => {
    setText(value)
    clearTimeout(timer)
    timer = setTimeout(search, 300)
  }
  // Back right after a word: it counts, now and not on a page that is gone.
  onCleanup(() => timer !== undefined && search())

  const rows = () => boardRows()
  const shown = createMemo(() => {
    const f = filters()
    const ctx = matchContext()
    return rows().filter(matcher(f, ctx)).length
  })
  const counts = (key: FacetKey) => facetCounts(rows(), filters(), matchContext(), key)

  /** The options of a facet: the ones some card has, and the ones chosen. */
  const options = (key: Exclude<FacetKey, 'updated'>, all: Option[]) => {
    const n = counts(key)
    const chosen = filters()[key]
    return all
      .filter((o) => (n.get(o.value) ?? 0) > 0 || chosen.includes(o.value))
      .map((o) => ({ ...o, n: n.get(o.value) ?? 0 }))
  }

  const assigneeOptions = createMemo(() => {
    const ids = new Set([...agents().map((a) => a.id), ...rows().flatMap((r) => (r.assignee ? [r.assignee] : []))])
    return options('assignees', [
      { value: '', label: 'Nobody yet' },
      ...[...ids].map((id) => ({
        value: id,
        label: personOf(id).name,
        hue: personOf(id).hue,
      })),
    ])
  })
  const priorityOptions = createMemo(() =>
    options(
      'priorities',
      [...(meta()?.priorities ?? [])].reverse().map((p) => ({ value: p, label: priorityLabel(p) })),
    ),
  )
  const allLabelOptions = createMemo(() =>
    options(
      'labels',
      allLabels(rows()).map((l) => ({ value: l, label: l })),
    ),
  )
  const labelOptions = () => (allLabelsShown() ? allLabelOptions() : allLabelOptions().slice(0, LABELS_SHOWN))
  const projectOption = (p: Project) => ({ value: p.id, label: p.name, hue: projectHue(p.color) })
  const projectOptions = createMemo(() =>
    options('projects', [
      { value: '', label: 'No project' },
      ...projects()
        .filter((p) => !p.run)
        .map(projectOption),
    ]),
  )
  const runOptions = createMemo(() =>
    options(
      'projects',
      projects()
        .filter((p) => p.run)
        .map(projectOption),
    ),
  )
  const releaseOptions = createMemo(() =>
    options('releases', [
      { value: '', label: 'No release' },
      ...releases().map((r) => ({ value: r.id, label: r.name })),
    ]),
  )

  const milestoneOptions = createMemo(() =>
    options('milestones', [
      { value: '', label: 'No milestone' },
      ...milestones()
        .filter((m) => !filters().projects.length || filters().projects.includes(m.project_id))
        .map((m) => ({ value: m.id, label: m.name, hue: projectHue(projectOf(m.project_id)?.color) })),
    ]),
  )

  const facet = (title: string, key: Exclude<FacetKey, 'updated'>, list: () => (Option & { n: number })[]) => (
    <Show when={list().length > 0}>
      <Column gap={6}>
        <Text role="micro" tone="muted">
          {title}
        </Text>
        <Row gap={6} wrap>
          <For each={list()}>
            {(o) => (
              <Chip
                text={`${o.label} ${o.n}`}
                hue={o.hue ?? 'none'}
                selected={filters()[key].includes(o.value)}
                onPress={() => update({ [key]: toggled(filters()[key], o.value) } as Partial<Filters>)}
              />
            )}
          </For>
        </Row>
      </Column>
    </Show>
  )

  return (
    <Page
      testTag="filters-page"
      title="Filters"
      subtitle={complete() ? `${shown()} of ${plural(rows().length, 'ticket')}` : null}
      top={
        <TextField
          testTag="filter-text"
          padding={[8, 12]}
          value={text()}
          onChange={typed}
          placeholder="Key or title"
          leadingIcon="search"
          keyboard="search"
          imeAction="search"
          clearable
        />
      }
      bottom={
        <Row gap={8} padding={[8, 12]}>
          <Button
            testTag="clear-filters"
            weight={1}
            enabled={activeCount(filters()) > 0}
            onPress={() => {
              // A search still waiting for its pause would bring the text back.
              clearTimeout(timer)
              setText('')
              setFilters(EMPTY_FILTERS)
            }}
          >
            Clear all
          </Button>
          <Button testTag="show-tickets" weight={1} kind="primary" onPress={() => iii.nav.popToRoot()}>
            {complete() ? `Show ${shown()} ${shown() === 1 ? 'ticket' : 'tickets'}` : 'Show tickets'}
          </Button>
        </Row>
      }
    >
      <Show
        when={complete()}
        fallback={
          <Show
            when={!readingAll() && loadError()}
            fallback={
              <Column gap={8} padding={24} align="center">
                <Spinner />
                <Text role="small" tone="muted">
                  Reading the whole board…
                </Text>
              </Column>
            }
          >
            {(message: () => string) => (
              <StatusPanel
                testTag="filters-error"
                variant="alert"
                headline="Couldn't read the whole board"
                detail={message()}
                padding={[8, 12]}
                action={
                  <Button small enabled={online()} onPress={readAll}>
                    Retry
                  </Button>
                }
              />
            )}
          </Show>
        }
      >
        <Scroll>
          <Column gap={16} padding={[12, 16]}>
            <Column gap={6}>
              <Text role="micro" tone="muted">
                Updated
              </Text>
              <Row gap={6} wrap testTag="filter-updated">
                <For each={UPDATED_WINDOWS}>
                  {(w) => (
                    <Chip
                      text={w.label}
                      selected={filters().updated === w.id}
                      onPress={() => update({ updated: w.id })}
                    />
                  )}
                </For>
              </Row>
            </Column>
            {facet('Assignee', 'assignees', assigneeOptions)}
            {facet('Priority', 'priorities', priorityOptions)}
            {facet('Labels', 'labels', labelOptions)}
            <Show when={filters().labels.length > 1}>
              <Segmented
                testTag="label-mode"
                compact
                options={['Any of them', 'All of them']}
                selected={filters().labelMode === 'all' ? 1 : 0}
                onSelect={(i: number) => update({ labelMode: i === 1 ? 'all' : 'any' })}
              />
            </Show>
            <Show when={!allLabelsShown() && allLabelOptions().length > LABELS_SHOWN}>
              <Button small kind="ghost" onPress={() => setAllLabelsShown(true)}>
                Show all labels
              </Button>
            </Show>
            {facet('Project', 'projects', projectOptions)}
            {facet('Agent runs', 'projects', runOptions)}
            <Show when={milestones().length > 0}>{facet('Milestone', 'milestones', milestoneOptions)}</Show>
            {facet('Release', 'releases', releaseOptions)}
          </Column>
        </Scroll>
      </Show>
    </Page>
  )
}
