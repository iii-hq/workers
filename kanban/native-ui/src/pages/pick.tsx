/**
 * The pickers (design §2): one page for an agent, a ticket (a parent, or an
 * existing ticket to attach), a label, a project or a release. Pushed by the
 * ticket screen, the new ticket and the card menu; it leaves through
 * `nav.pop({value})`, where `null` is "none" and Back is no answer at all.
 * What a ticket comes after is several tickets: chosen here and saved here, so
 * that what the worker has against one of them is said over the choice.
 */

import {
  Button,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  EmptyState,
  Icon,
  iii,
  type JsonObject,
  List,
  ListRow,
  onCleanup,
  onMount,
  Page,
  Row,
  Show,
  Spinner,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { type Agent, kanban, type Project, type Release, type Summary, type Ticket } from '../api'
import { scene } from '../derived'
import { allLabels, fold, toggled } from '../filters'
import { listed, plural, projectHue, shortDate, statusLabel } from '../format'
import { faceHue } from '../look'
import { keyNumber, pickRefusal } from '../rules'
import { isOpen } from '../stages'
import {
  agents,
  columns,
  loadAgents,
  OFFLINE,
  onChange,
  online,
  projectOf,
  projects,
  readable,
  releases,
  unsure,
  wrote,
} from '../state'

export type PickKind = 'agent' | 'ticket' | 'label' | 'project' | 'release'

export interface PickParams {
  kind: PickKind
  /** The value now (an agent, project or release id), shown selected. */
  current?: string | null
  /** `ticket`: which tickets qualify. */
  mode?: 'parent' | 'attach' | 'after'
  /** `ticket`: the ticket asking (never a choice). */
  self?: string
  /** `after`: its key, its project, and the ids of the tickets it comes after now. */
  key?: string
  project?: string | null
  chosen?: string[]
  /** `label`: the labels the ticket already has. */
  exclude?: string[]
  /** `project`: the runs of the agent kits alone, to look at one. */
  runs?: boolean
}

/** Pushes the picker; resolves with the choice (`value: null` = none), or null after Back. */
export async function pick(params: PickParams): Promise<{ value: string | null } | null> {
  const result = await iii.nav.push<{ value: string | null }>('pick', params as unknown as JsonObject)
  if (!result || typeof result !== 'object') return null
  const value = (result as { value?: unknown }).value
  return { value: typeof value === 'string' ? value : null }
}

/** Chooses what a ticket comes after, and saves it: whether it did. */
export const pickAfter = async (t: Ticket): Promise<boolean> =>
  !!(await pick({
    kind: 'ticket',
    mode: 'after',
    self: t.id,
    key: t.key,
    project: t.project_id,
    chosen: t.after.map((a) => a.id),
  }))

/** Tickets listed at once: past these, a search finds the others. */
const MOST_TICKETS = 200

/** An agent id, null for nobody, undefined after Back. */
export async function pickAgent(current: string | null): Promise<string | null | undefined> {
  const picked = await pick({ kind: 'agent', current })
  return picked ? picked.value : undefined
}

interface PickRow {
  key: string
  /** 0 a choice, 1 a section header. */
  kind: 0 | 1
  title: string
  subtitle: string
  icon: string
  hue: string
  selected: boolean
  enabled: boolean
  /** What the choice returns; `` = none. */
  value: string
}

const TITLES: Record<PickKind, string> = {
  agent: 'Assignee',
  ticket: 'Ticket',
  label: 'Add label',
  project: 'Project',
  release: 'Release',
}

const choice = (fields: Partial<PickRow> & { key: string; title: string; value: string }): PickRow => ({
  kind: 0,
  subtitle: '',
  icon: 'circle',
  hue: 'none',
  selected: false,
  enabled: true,
  ...fields,
})
const tooMany = (n: number) => `${plural(n - MOST_TICKETS, 'more ticket')}: search for a word of the title or a number`
const header = (title: string): PickRow => choice({ key: `h:${title}`, kind: 1, title, value: '', enabled: false })

export function PickPage(props: { params: JsonObject }) {
  const page = usePage()
  const params = props.params as unknown as PickParams
  const kind = params.kind
  const current = typeof params.current === 'string' ? params.current : null
  const rows = createList<PickRow>({ key: 'key', kind: 'kind' })
  const [text, setText] = createSignal('')
  const [query, setQuery] = createSignal('')
  // Tickets and labels need the whole board: read here, the board on screen may hold only its first rows.
  const [tickets, setTickets] = createSignal<Summary[] | null>(null)
  const [error, setError] = createSignal<string | null>(null)
  let timer: number | undefined
  const several = kind === 'ticket' && params.mode === 'after'
  const was: readonly string[] = (several && params.chosen) || []
  const [chosen, setChosen] = createSignal(was)
  const [saving, setSaving] = createSignal(false)
  /** Why what was chosen isn't saved. */
  const [refused, setRefused] = createSignal('')

  const needsBoard = kind === 'ticket' || kind === 'label'
  onMount(() => {
    if (kind === 'agent') void loadAgents()
    if (needsBoard) {
      kanban.board().then(
        (read) => setTickets(read.columns.flatMap((c) => c.rows)),
        (err: unknown) => setError(readable(err)),
      )
    }
  })

  onCleanup(() => clearTimeout(timer))
  // Nothing is written on a ticket that was deleted while the person chose.
  let deleted = false
  onCleanup(
    onChange(({ ticket: t }, late) => {
      if (t && t.id === params.self && !late) deleted = !!t.deleted_at
    }),
  )
  const typed = (value: string) => {
    setText(value)
    clearTimeout(timer)
    timer = setTimeout(() => setQuery(value.trim()), 200)
  }
  const matchesQuery = (...texts: string[]) => {
    const q = fold(query())
    return !q || texts.some((t) => fold(t).includes(q))
  }

  const all = createMemo((): PickRow[] => {
    switch (kind) {
      case 'agent': {
        const row = (a: Agent) =>
          choice({
            key: a.id,
            title: a.name,
            subtitle: a.person ? '' : a.id,
            icon: a.person ? 'user-round' : 'bot',
            hue: faceHue(a.name, a.color),
            value: a.id,
            selected: a.id === current,
          })
        const found = (list: PickRow[]) => list.filter((r) => matchesQuery(r.title, r.subtitle))
        // Nothing new goes to somebody who left.
        const people = found(
          agents()
            .filter((a) => a.person && !a.gone)
            .map(row),
        )
        const profiles = found(
          agents()
            .filter((a) => !a.person)
            .map(row),
        )
        return [
          ...found([
            choice({ key: '@none', title: 'Nobody yet', icon: 'circle-dashed', value: '', selected: current === null }),
            choice({ key: 'user', title: 'You', icon: 'user-round', value: 'user', selected: current === 'user' }),
          ]),
          ...people,
          ...(people.length && profiles.length ? [header('Your agents')] : []),
          ...profiles,
        ]
      }
      case 'project': {
        // Active projects; the current one stays listed even when archived.
        const list = projects().filter((p) => (!p.archived || p.id === current) && matchesQuery(p.name))
        const row = (p: Project) =>
          choice({
            key: p.id,
            title: p.archived ? `${p.name} (archived)` : p.name,
            subtitle: plural(p.total, 'ticket'),
            icon: p.run ? 'bot' : 'folder',
            hue: projectHue(p.color),
            value: p.id,
            selected: p.id === current,
          })
        const runs = list.filter((p) => p.run).map(row)
        if (params.runs === true) return runs
        return [
          ...(matchesQuery('No project')
            ? [
                choice({
                  key: 'none',
                  title: 'No project',
                  icon: 'circle-dashed',
                  value: '',
                  selected: current === null,
                }),
              ]
            : []),
          ...list.filter((p) => !p.run).map(row),
          ...(runs.length ? [header('Agent runs'), ...runs] : []),
        ]
      }
      case 'release': {
        const row = (r: Release) =>
          choice({
            key: r.id,
            title: r.name,
            subtitle: [shortDate(r.target_at), plural(r.total, 'ticket')].filter(Boolean).join(' · '),
            icon: 'rocket',
            value: r.id,
            selected: r.id === current,
          })
        const open = releases().filter((r) => !r.released && matchesQuery(r.name))
        const shipped = releases().filter((r) => r.released && matchesQuery(r.name))
        return [
          ...(matchesQuery('No release')
            ? [
                choice({
                  key: 'none',
                  title: 'No release',
                  icon: 'circle-dashed',
                  value: '',
                  selected: current === null,
                }),
              ]
            : []),
          ...open.map(row),
          ...(shipped.length ? [header('Released'), ...shipped.map(row)] : []),
        ]
      }
      case 'label': {
        const have = new Set((params.exclude ?? []).map((l) => l.toLowerCase()))
        const labels = allLabels(tickets() ?? []).filter((l) => !have.has(l.toLowerCase()) && matchesQuery(l))
        const typedLabel = query()
        const exists =
          typedLabel && allLabels(tickets() ?? []).some((l) => l.toLowerCase() === typedLabel.toLowerCase())
        return [
          ...(typedLabel && !exists && !have.has(typedLabel.toLowerCase())
            ? [
                choice({
                  key: `+${typedLabel}`,
                  title: `Create label "${typedLabel}"`,
                  icon: 'plus',
                  value: typedLabel,
                }),
              ]
            : []),
          ...labels.map((l) => choice({ key: l, title: l, icon: 'tag', value: l })),
        ]
      }
      case 'ticket': {
        const list = tickets() ?? []
        const keys = new Map(list.map((t) => [t.id, t.key]))
        const parents = new Set(list.filter((t) => t.parent_id).map((t) => t.parent_id as string))
        const self = typeof params.self === 'string' ? params.self : ''
        if (several) {
          const { stages } = scene()
          const place = (t: Summary) =>
            was.includes(t.id) ? 0 : !isOpen(stages.get(t.status)) ? 3 : t.project_id === params.project ? 1 : 2
          const found = list
            .filter((t) => t.id !== self && matchesQuery(t.key, t.title))
            .sort((a, b) => place(a) - place(b) || keyNumber(a.key) - keyNumber(b.key))
          return [
            ...found.slice(0, MOST_TICKETS).map((t) =>
              choice({
                key: t.id,
                title: `${t.key}  ${t.title}`,
                subtitle: [
                  statusLabel(columns(), t.status),
                  t.project_id === params.project ? '' : projectOf(t.project_id)?.name,
                ]
                  .filter(Boolean)
                  .join(', '),
                icon: chosen().includes(t.id) ? 'circle-check' : 'circle',
                selected: chosen().includes(t.id),
                value: t.id,
              }),
            ),
            ...(found.length > MOST_TICKETS ? [header(tooMany(found.length))] : []),
          ]
        }
        const mode = params.mode === 'attach' ? 'attach' : 'parent'
        const found = list
          .filter((t) => t.id !== self && matchesQuery(t.key, t.title))
          .map((t) => ({ t, why: pickRefusal(t, self, mode, parents, keys) }))
          .sort((a, b) => Number(!!a.why) - Number(!!b.why) || keyNumber(a.t.key) - keyNumber(b.t.key))
        return [
          ...found.slice(0, MOST_TICKETS).map(({ t, why }) =>
            choice({
              key: t.id,
              title: `${t.key}  ${t.title}`,
              subtitle: why ? `Can't: ${why}` : statusLabel(columns(), t.status),
              icon: 'circle',
              value: mode === 'parent' ? t.key : t.id,
              enabled: !why,
            }),
          ),
          ...(found.length > MOST_TICKETS ? [header(tooMany(found.length))] : []),
        ]
      }
    }
  })
  createEffect(() => rows.set(all()))

  const choose = (item: PickRow) => {
    if (!item.enabled || item.kind !== 0) return
    if (several) {
      if (saving()) return
      setRefused('')
      return void setChosen(toggled(chosen(), item.value))
    }
    page.pop({ value: item.value || null })
  }
  /** What is chosen, which the search may hide. */
  const words = () => {
    const keys = new Map(tickets()?.map((t) => [t.id, t.key]))
    return `After ${listed(chosen().flatMap((id) => keys.get(id) ?? [])) || 'no ticket'}`
  }
  const same = () => chosen().length === was.length && chosen().every((id) => was.includes(id))
  const save = async () => {
    if (saving()) return
    if (!online()) return void setRefused(OFFLINE)
    if (deleted) return void setRefused(`${params.key} was deleted`)
    setSaving(true)
    setRefused('')
    try {
      // Only what the person did to the list: what somebody else did to it meanwhile stays.
      const added = chosen().filter((id) => !was.includes(id))
      const removed = was.filter((id) => !chosen().includes(id))
      const id = params.self ?? ''
      wrote(
        await kanban.update(id, {
          ...(added.length && { add_after: added }),
          ...(removed.length && { remove_after: removed }),
        }),
      )
      page.pop({ value: id })
    } catch (err) {
      setRefused(unsure(err) ? `It isn't known whether it was saved. ${readable(err)}` : readable(err))
    } finally {
      setSaving(false)
    }
  }
  const searchable = () => needsBoard || all().length > 8 || !!text()

  return (
    <Page
      testTag="pick"
      title={params.runs === true ? 'Agent runs' : several ? `${params.key} comes after` : (TITLES[kind] ?? 'Pick')}
      top={
        <Show when={searchable()}>
          <TextField
            testTag="pick-search"
            padding={[8, 12]}
            value={text()}
            onChange={typed}
            placeholder={kind === 'label' ? 'Find or create a label' : kind === 'ticket' ? 'Key or title' : 'Search'}
            leadingIcon="search"
            keyboard="search"
            imeAction={kind === 'label' ? 'done' : 'search'}
            autofocus={needsBoard}
            clearable
            onSubmit={() => {
              // What was typed counts now, not after the search's pause.
              clearTimeout(timer)
              setQuery(text().trim())
              const first = all().find((r) => r.kind === 0 && r.enabled)
              if (kind === 'label' && first) choose(first)
            }}
          />
        </Show>
      }
      bottom={
        <Show when={several}>
          <Column gap={8} padding={[8, 12]}>
            <Text testTag="pick-refused" role="small" tone="danger" visible={!!refused()}>
              {refused()}
            </Text>
            <Row gap={12}>
              <Text testTag="pick-chosen" role="small" tone="muted" weight={1} maxLines={2}>
                {tickets() ? words() : ''}
              </Text>
              <Button
                testTag="pick-save"
                kind="primary"
                loading={saving()}
                enabled={online() && !!tickets() && !same()}
                onPress={() => void save()}
              >
                Save
              </Button>
            </Row>
          </Column>
        </Show>
      }
    >
      <List
        testTag="pick-list"
        weight={1}
        source={rows}
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.subtitle}
              selected={row.selected}
              enabled={row.enabled}
              onPress={choose}
              leading={<Icon name={row.icon} hue={row.hue} size={18} tone="muted" />}
            />
          ),
          (row) => <Text role="micro" tone="muted" padding={[16, 16, 4, 16]} text={row.title} />,
        ]}
        empty={
          <Show when={!needsBoard || tickets() || error()} fallback={<Spinner padding={24} />}>
            <EmptyState
              testTag="pick-empty"
              icon={error() ? 'triangle-alert' : 'search'}
              title={error() ? "Couldn't read the board" : 'Nothing to pick'}
              description={error() ?? (query() ? 'Nothing matches the search.' : undefined)}
            />
          </Show>
        }
      />
    </Page>
  )
}
