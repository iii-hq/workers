import {
  Button,
  Card,
  CardBody,
  CardHeader,
  EmptyState,
  type Host,
  IconButton,
  type PanelContextEvent,
  Select,
  Skeleton,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { ChevronDown, ChevronRight, RefreshCw, Route as RouteIcon } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import {
  nodeId,
  type RouteExitNode,
  type RouteFocus,
  type RouteSummary,
  readExitNodes,
  readRoutes,
  routeFocusOf,
  type SeenNodes,
  withFirst,
} from '../lib/egress'
import { RouteHeadings, RouteLine } from './RouteLine'
import { type ServerRead, ServerRow } from './ServerRow'

const SOURCES = ['tailscale::egress::on-changed']

/** Requests (`panelContext.id`) already followed: the host hands the last one to every mount. */
const followed = new Set<number>()

/** Another page's request to show the egress routes, once: `open` is called, and the route waits to be shown. */
export function useRouteFocus(panelContext: PanelContextEvent | undefined, open: () => void): [RouteFocus | null, () => void] {
  const [focus, setFocus] = useState<RouteFocus | null>(null)
  useEffect(() => {
    const next = routeFocusOf(panelContext)
    if (!next || followed.has(next.id)) return
    followed.add(next.id)
    open()
    setFocus(next)
  }, [panelContext, open])
  return [focus, useCallback(() => setFocus(null), [])]
}

function nodeLabel(node: RouteExitNode) {
  return `${node.dns_name.split('.')[0] || node.name}${node.online ? '' : ' (offline)'}`
}

type RouteDetailsProps = { host: Host; route: RouteSummary; onChanged: () => void }

function RouteDetails({ host, route, onChanged }: RouteDetailsProps) {
  const [seen, setSeen] = useState<(SeenNodes & { route: RouteSummary }) | null>(null)
  const [choice, setChoice] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)

  // Again whenever the routes were read again, which makes `route` a new object.
  useEffect(() => {
    if (route.locked) {
      setSeen(null)
      return
    }
    let latest = true
    void readExitNodes(host.iii, route.route).then((next) => {
      if (latest) setSeen({ ...next, route })
    })
    return () => {
      latest = false
    }
  }, [host, route])

  // listed_as belongs to the settings at the time of the read. Keep the picker visible while it catches up.
  const fresh = seen?.route === route
  const nodes = seen?.nodes ?? []
  const first = nodes.find((node) => node.listed_as != null && node.listed_as === route.exit_nodes[0])
  const current = first ? nodeId(first) : undefined
  // A choice counts only while that device still offers itself.
  const chosen = nodes.find((node) => nodeId(node) === choice)

  // The choice is the route's setting now, whoever set it: nothing is left to apply or to report.
  useEffect(() => {
    if (!fresh || choice === null || choice !== current) return
    setChoice(null)
    setError(null)
  }, [fresh, choice, current])

  const apply = async (node: RouteExitNode) => {
    setSaving(true)
    setError(null)
    try {
      await host.iii.call('tailscale::egress::routes::set', {
        route: route.route,
        exit_nodes: withFirst(route.exit_nodes, node),
        // The whole list is written, so the worker refuses when somebody else has changed it since it was read.
        expected_exit_nodes: route.exit_nodes,
      })
    } catch (cause) {
      setError(errorMessage(cause))
    } finally {
      setSaving(false)
      // Refused or not: the routes may no longer be the ones shown.
      onChanged()
    }
  }

  return (
    <CardBody className="ts-card-body">
      <dl className="ts-facts ts-facts-grid">
        <div>
          <dt>When its exit node is down</dt>
          <dd>{route.on_down === 'fail-over' ? 'uses the next one' : 'stops the traffic'}</dd>
        </div>
        <div>
          <dt>Proxy</dt>
          <dd className="ts-mono">{[route.proxy, route.http_proxy].filter(Boolean).join(' · ')}</dd>
        </div>
      </dl>
      {route.locked ? (
        <p className="ts-note">This route is locked in the worker's settings, so its exit node cannot be changed here.</p>
      ) : seen === null ? (
        <div className="ts-skeletons" aria-busy="true" role="status" aria-label={`Loading the exit nodes of ${route.route}`}>
          <Skeleton className="ts-skeleton" />
        </div>
      ) : nodes.length === 0 ? (
        <p className="ts-note">{seen.reason ?? 'No device on its tailnet offers itself as an exit node.'}</p>
      ) : (
        <>
          <Select
            aria-label={`Exit node of ${route.route}`}
            value={chosen ? nodeId(chosen) : current}
            placeholder={`${route.exit_nodes[0]} (cannot be used now)`}
            options={nodes.map((node) => ({ value: nodeId(node), label: nodeLabel(node), description: node.dns_name }))}
            onChange={setChoice}
            disabled={saving}
          />
          <div className="ts-actions">
            <Button
              variant="primary"
              disabled={saving || !fresh || !chosen || choice === current}
              onClick={() => {
                if (chosen) void apply(chosen)
              }}
            >
              {saving ? 'Applying…' : 'Apply'}
            </Button>
          </div>
          <p className="ts-note">Applying starts the route again. That cuts its open connections and ends a switch made with egress::use.</p>
        </>
      )}
      {error ? <StatusPanel variant="alert" headline="The exit node was not changed" detail={error} /> : null}
    </CardBody>
  )
}

function RouteCard({ requested, ...props }: RouteDetailsProps & { requested: boolean }) {
  const { route } = props
  const [open, setOpen] = useState(requested)
  useEffect(() => {
    if (requested) setOpen(true)
  }, [requested])

  return (
    <Card className="ts-card" data-route={route.route} role="group" aria-label={`Egress route ${route.route}`} tabIndex={-1}>
      <CardHeader className="ts-route-head">
        <RouteLine route={route} expanded={open} />
        <IconButton
          label={`Details for ${route.route}`}
          variant="ghost"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
        </IconButton>
      </CardHeader>
      {open && <RouteDetails {...props} />}
    </Card>
  )
}

type EgressRoutesProps = {
  host: Host
  focus: RouteFocus | null
  onShown: () => void
  statusRead?: ServerRead
}

/** The egress routes, read again whenever one changes. `focus` brings one into view, then `onShown` is called. */
export function EgressRoutes({ host, focus, onShown, statusRead }: EgressRoutesProps) {
  const [reload, setReload] = useState(0)
  const { data, loading, error, refresh } = useWorkerLive({
    iii: host.iii,
    sources: SOURCES,
    fetch: () => readRoutes(host.iii),
    handlerId: 'iii::tailscale-ui::egress-routes',
  })
  const section = useRef<HTMLDivElement>(null)
  /** The route last asked for, when there was none of that name. */
  const [missing, setMissing] = useState<string | null>(null)
  /** The request the routes were read again for. */
  const readFor = useRef<number | null>(null)

  const reloadAll = () => {
    refresh()
    setReload((value) => value + 1)
  }

  useEffect(() => {
    if (!focus || data === null) return
    const cards = section.current?.querySelectorAll<HTMLElement>('[data-route]') ?? []
    const card = [...cards].find((candidate) => candidate.dataset.route === focus.route)
    if (!card && focus.route !== null) {
      // It may have just been added: it comes with the read under way, or with one more.
      if (loading || error) return
      if (readFor.current !== focus.id) {
        readFor.current = focus.id
        refresh()
        return
      }
    }
    card?.scrollIntoView({ block: 'center' })
    card?.focus({ preventScroll: true })
    setMissing(card ? null : focus.route)
    onShown()
  }, [focus, data, loading, error, refresh, onShown])

  // Once it is there, the request is answered, also when it is removed again later.
  useEffect(() => {
    setMissing((now) => (data?.some((route) => route.route === now) ? null : now))
  }, [data])

  return (
    <div className="ts-routes" ref={section}>
      <div className="ts-actions ts-routes-head">
        <p className="ts-note">Programs pointed at a route's proxy leave through its exit node. iii doesn't know which programs those are.</p>
        <IconButton label="Reload egress routes" variant="ghost" disabled={loading} onClick={reloadAll}>
          <RefreshCw size={16} />
        </IconButton>
      </div>
      <ServerRow host={host} reload={reload} statusRead={statusRead} />
      {error ? <StatusPanel variant="alert" headline="The egress routes could not be read" detail={error} /> : null}
      {missing !== null && !focus && !error && !data?.some((route) => route.route === missing) ? (
        <StatusPanel variant="warn" headline={`There is no egress route named ${missing}`} />
      ) : null}
      {data === null ? (
        error ? null : (
          <div className="ts-skeletons" aria-busy="true" role="status" aria-label="Loading egress routes">
            <Skeleton className="ts-skeleton" />
            <Skeleton className="ts-skeleton" />
          </div>
        )
      ) : data.length === 0 ? (
        <EmptyState
          icon={RouteIcon}
          title="No egress routes"
          description="A route sends chosen programs out through an exit node. Create one with tailscale::egress::routes::set."
        />
      ) : (
        <>
          <RouteHeadings />
          {data.map((route) => (
            <RouteCard key={route.route} host={host} route={route} requested={focus?.route === route.route} onChanged={refresh} />
          ))}
        </>
      )}
    </div>
  )
}
