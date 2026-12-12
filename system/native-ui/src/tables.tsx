/**
 * Processes, iii workers and Containers: what uses the machine, as rows of
 * NAME / CPU / MEMORY. Each follows an observable the worker scans every
 * 3 s, and only while observed (`system::on-processes`, `on-workers`,
 * `on-containers`), so the scan costs nothing off screen.
 */
import { Column, createMemo, defineWidget, param, Show, useWidget, Widget } from '@iii-dev/native-ui'
import { bytesText, num } from './data'
import { useObserved } from './follow'
import { body, Missing, Ready, Table, type TableRow } from './ui'

/** The rows a table's body holds (22 high, under a header): M 3, L and XL 11; a List that fits says the rest. */
const fitRows = (box: { w: number; h: number }, size: string) =>
  Math.max(3, Math.min(12, Math.floor((body(box, size).h - 28) / 22)))

/** A share of one core: `12%`, `0.4%`, `143%`. */
export const cpuText = (n: number | null) =>
  n === null ? '–' : `${n < 10 ? n.toFixed(1).replace(/\.0$/, '') : Math.round(n)}%`
const memText = (n: number | null) => (n === null ? '–' : bytesText(n))

interface Usage {
  key: string
  name: string
  cpu: number | null
  mem: number | null
  extra: string
}

/** The entries of `list` that have a name, checked one by one. */
function entries(list: unknown, read: (o: Record<string, unknown>) => Usage | null): Usage[] {
  if (!Array.isArray(list)) return []
  const out: Usage[] = []
  const seen = new Set<string>()
  for (const item of list) {
    if (!item || typeof item !== 'object') continue
    const u = read(item as Record<string, unknown>)
    if (!u || seen.has(u.key)) continue
    seen.add(u.key)
    out.push(u)
  }
  return out
}

function tableRows(list: Usage[], by: 'cpu' | 'memory', n: number, wide: boolean): TableRow[] {
  return [...list]
    .sort((a, b) => (by === 'memory' ? (b.mem ?? -1) - (a.mem ?? -1) : (b.cpu ?? -1) - (a.cpu ?? -1)))
    .slice(0, n)
    .map((u) => ({ key: u.key, name: u.name, cpu: cpuText(u.cpu), mem: memText(u.mem), extra: u.extra, wide }))
}

// ── Processes ───────────────────────────────────────────────────────────────

export const processes = defineWidget({
  title: 'Processes',
  icon: 'list',
  blurb: 'The processes using the most CPU or memory, live',
  sizes: ['M', 'L', 'XL'],
  params: {
    sort: param.one(
      [
        { value: 'cpu', label: 'CPU' },
        { value: 'memory', label: 'Memory' },
      ],
      { label: 'Sort by', default: 'cpu' },
    ),
  },
  view: ProcessesView,
})

function ProcessesView() {
  const w = useWidget<typeof processes>()
  const feed = useObserved('system::on-processes', (p) => {
    const list = (p as { processes?: unknown })?.processes
    if (!Array.isArray(list)) return null
    return entries(list, (o) => {
      const pid = num(o.pid)
      if (pid === null || typeof o.name !== 'string') return null
      return { key: String(pid), name: o.name || String(pid), cpu: num(o.cpu), mem: num(o.mem), extra: String(pid) }
    })
  })
  const by = () => (w.params().sort === 'memory' ? 'memory' : 'cpu')
  const rows = createMemo(() => tableRows(feed.data() ?? [], by(), fitRows(w.box(), w.size()), w.size() === 'XL'))

  return (
    <Widget subtitle={by() === 'memory' ? 'By memory' : 'By CPU'} open="root" testTag="processes">
      <Ready tag="processes" ready={feed.data() !== null} error={feed.error()}>
        <Column gap={6} weight={1}>
          <Table tag="processes" rows={rows()} extra={w.size() === 'XL' ? 'PID' : undefined} />
        </Column>
      </Ready>
    </Widget>
  )
}

// ── iii workers ─────────────────────────────────────────────────────────────

export const workers = defineWidget({
  title: 'iii workers',
  icon: 'boxes',
  blurb: "Each iii worker's CPU and memory, its whole process tree, live",
  sizes: ['M', 'L', 'XL'],
  view: WorkersView,
})

function WorkersView() {
  const w = useWidget<typeof workers>()
  const feed = useObserved('system::on-workers', (p) => {
    const list = (p as { workers?: unknown })?.workers
    if (!Array.isArray(list)) return null
    return entries(list, (o) => {
      if (typeof o.name !== 'string' || !o.name) return null
      const pids = Array.isArray(o.pids) ? o.pids.length : (num(o.pids) ?? 0)
      return { key: o.name, name: o.name, cpu: num(o.cpu), mem: num(o.mem), extra: String(pids) }
    })
  })
  const list = () => feed.data() ?? []
  const rows = createMemo(() => tableRows(list(), 'cpu', fitRows(w.box(), w.size()), w.size() === 'XL'))
  const totals = () => {
    const cpu = list().reduce((a, u) => a + (u.cpu ?? 0), 0)
    const mem = list().reduce((a, u) => a + (u.mem ?? 0), 0)
    return `${cpuText(cpu)} CPU · ${memText(mem)}`
  }

  return (
    <Widget
      subtitle={feed.data() ? totals() : undefined}
      badge={feed.data() ? String(list().length) : undefined}
      open="root"
      testTag="workers"
    >
      <Ready tag="workers" ready={feed.data() !== null} error={feed.error()}>
        <Show
          when={list().length > 0}
          fallback={
            <Missing tag="workers" icon="boxes" title="No workers" text="No iii worker runs on this machine." />
          }
        >
          <Column gap={6} weight={1}>
            <Table tag="workers" rows={rows()} extra={w.size() === 'XL' ? 'PROCS' : undefined} />
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Containers ──────────────────────────────────────────────────────────────

export const containers = defineWidget({
  title: 'Containers',
  icon: 'container',
  blurb: 'The containers running, with their CPU and memory',
  sizes: ['M', 'L', 'XL'],
  view: ContainersView,
})

function ContainersView() {
  const w = useWidget<typeof containers>()
  const feed = useObserved('system::on-containers', (p) => {
    if (!p || typeof p !== 'object') return null
    const o = p as { containers?: unknown; unsupported?: unknown }
    if (o.unsupported === true) return { unsupported: true, list: [] as Usage[] }
    if (!Array.isArray(o.containers)) return null
    return {
      unsupported: false,
      list: entries(o.containers, (c) => {
        if (typeof c.id !== 'string' || !c.id) return null
        const name = typeof c.name === 'string' && c.name ? c.name : c.id.slice(0, 12)
        return { key: c.id, name, cpu: num(c.cpu), mem: num(c.mem), extra: c.id.slice(0, 12) }
      }),
    }
  })
  const list = () => feed.data()?.list ?? []
  const rows = createMemo(() => tableRows(list(), 'cpu', fitRows(w.box(), w.size()), w.size() === 'XL'))
  const count = () => `${list().length} container${list().length === 1 ? '' : 's'} running`

  return (
    <Widget
      subtitle={feed.data() && !feed.data()?.unsupported ? count() : undefined}
      badge={feed.data() && !feed.data()?.unsupported ? String(list().length) : undefined}
      open="root"
      testTag="containers"
    >
      <Ready tag="containers" ready={feed.data() !== null} error={feed.error()}>
        <Show
          when={!feed.data()?.unsupported}
          fallback={
            <Missing
              tag="containers"
              icon="container"
              title="No container runtime"
              text="The worker reads Docker and Podman containers; neither answers it on this machine."
            />
          }
        >
          <Show
            when={list().length > 0}
            fallback={
              <Missing
                tag="containers"
                icon="container"
                title="No containers running"
                text="Nothing runs in a container now."
              />
            }
          >
            <Column gap={6} weight={1}>
              <Table tag="containers" rows={rows()} extra={w.size() === 'XL' ? 'ID' : undefined} />
            </Column>
          </Show>
        </Show>
      </Ready>
    </Widget>
  )
}
