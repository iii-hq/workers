/**
 * The device page (terminal/instrument archetype): one rail with every device,
 * iOS simulators and Android emulators of this machine and those of the
 * `devices` worker's sources, beside one live phone. It is read again on every `on-device-changed`
 * event (so what Xcode or a terminal starts appears too); the stage shows the
 * chosen device with its controls and media. Under the narrow threshold it
 * becomes a drill-in: list, then the phone with a labelled back action.
 */

import {
  EmptyState,
  type EmptyStateAction,
  Eyebrow,
  type Host,
  IconButton,
  List,
  ListGroup,
  ListGroupLabel,
  ListItem,
  LiveBadge,
  PageBody,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  PageSidebar,
  Selector,
  Skeleton,
  StatusDot,
  StatusPanel,
  WorkerConfigurationDialog,
} from '@iii-dev/console-ui'
import { useContainerNarrow, usePaneState, useWorkerLive } from '@iii-dev/console-ui/hooks'
import { Cable, HardDrive, Plus, RefreshCw, Smartphone } from '@iii-workers/icons'
import { useEffect, useMemo, useRef, useState } from 'react'
import {
  DEFAULT_TENANT,
  type Device,
  DeviceApi,
  deviceKey,
  fnId,
  isBooted,
  ON_DEVICE_CHANGED,
  parseDeviceKey,
  runtimeLabel,
  WORKERS,
  type WorkerId,
} from '../lib/api'
import { whenWorkersChange } from '../lib/arrivals'
import { anyArrived, type Devices, NOTHING, readDevices } from '../lib/devices'
import { ComingRemote, OpenRemote } from '../remote/OpenRemote'
import { RemoteStage } from '../remote/RemoteStage'
import { byPlatform, modelKey, openKey, type Row, readRemoteKey, remoteRows } from '../remote/rows'
import { useRemote } from '../remote/useRemote'
import { CreateDeviceDialog } from './CreateDevice'
import { Stage } from './Stage'
import { StorageDialog } from './Storage'

/** What an older page kept, and other workers' panel links send: a bare udid. */
function chosenKey(kept: string | null, tenant: string) {
  if (!kept) return null
  return kept.includes('/') ? kept : deviceKey('ios-simulator', tenant, kept)
}

function deviceDot(d: Device) {
  if (d.recording) return <StatusDot tone="alert" pulse aria-hidden />
  if (isBooted(d)) return <StatusDot tone="ok" pulse={d.streaming} aria-hidden />
  if (d.state === 'Booting' || d.state === 'Shutting Down') return <StatusDot tone="warn" pulse aria-hidden />
  return <StatusDot tone="ink" aria-hidden />
}

/** Nothing to list. Where a problem stands above it already, it says no more. */
function NoDevices({ quiet, text, action }: { quiet: boolean; text: string; action?: EmptyStateAction }) {
  if (quiet) return null
  return <EmptyState compact icon={Smartphone} title="No devices" description={text} action={action} />
}

/** A worker that starts tells nobody of its devices: look when one arrives. */
function useArrivals(host: Host, missing: readonly WorkerId[], refresh: () => void) {
  const awaited = missing.join(' ')
  useEffect(() => {
    if (!awaited) return
    return whenWorkersChange(host, 'arrivals', () => {
      void anyArrived(host.iii, awaited.split(' ') as WorkerId[]).then((arrived) => arrived && refresh())
    })
  }, [host, awaited, refresh])
}

export function DevicesPage({
  host,
  panelSide = 'left',
  visible = true,
  onRequestClose,
  paneId,
  tabId,
  panelContext,
  commands,
}: { host: Host } & Partial<PageRenderProps>) {
  const pane = paneId || tabId || 'default'
  const [tenant, setTenant] = usePaneState(`ios-simulator:${pane}:tenant`, DEFAULT_TENANT)
  const [kept, setSelected] = usePaneState<string | null>(`ios-simulator:${pane}:udid`, null)
  const [drilled, setDrilled] = useState(false)
  const [creating, setCreating] = useState(false)
  const [storage, setStorage] = useState(false)
  const [tenants, setTenants] = useState<string[]>([DEFAULT_TENANT])
  const [tenantQuery, setTenantQuery] = useState('')
  /** What is chosen by the time an answer comes. */
  const keptNow = useRef(kept)
  keptNow.current = kept
  const chosen = readRemoteKey(kept)
  const isRemote = chosen !== null
  const selected = isRemote ? kept : chosenKey(kept, tenant)
  const remote = useRemote(host)
  const [settings, setSettings] = useState(false)
  /** Asked for just now: the list may not have it yet. */
  const [asked, setAsked] = useState<string | null>(null)
  const ios = useMemo(() => new DeviceApi(host.iii, 'ios-simulator', tenant), [host, tenant])
  const { ref, narrow } = useContainerNarrow()

  const last = useRef<{ tenant: string; found: Devices } | null>(null)
  const { data, loading, error, live, refresh } = useWorkerLive({
    iii: host.iii,
    sources: WORKERS.map((worker) => ({
      function_id: fnId(worker, ON_DEVICE_CHANGED),
      filters: { 'input.tenant': { $eq: tenant } },
    })),
    fetch: async () => {
      const before = last.current?.tenant === tenant ? last.current.found : NOTHING
      const found = await readDevices(host.iii, tenant, WORKERS, before)
      last.current = { tenant, found }
      return found
    },
    handlerId: 'iii::device-ui::devices',
  })
  const { devices, problems, workers, missing } = data ?? NOTHING
  const hasIos = workers.includes('ios-simulator')
  useArrivals(host, missing, refresh)

  // The observer follows the tenant; the list must too.
  // biome-ignore lint/correctness/useExhaustiveDependencies: refresh on tenant change only
  useEffect(() => refresh(), [tenant])

  useEffect(() => {
    void ios
      .tenants()
      .then((list) => setTenants(list.includes(tenant) ? list : [...list, tenant].sort()))
      .catch(() => {})
  }, [ios, tenant])

  // host.panels.open({ context: { worker?, tenant?, udid } }) — e.g. from a chat card.
  const appliedContext = useRef(0)
  useEffect(() => {
    if (!panelContext || panelContext.id === appliedContext.current) return
    appliedContext.current = panelContext.id
    const ctx = panelContext.context as { worker?: unknown; tenant?: unknown; udid?: unknown } | null
    const asked = typeof ctx?.tenant === 'string' ? ctx.tenant : tenant
    if (typeof ctx?.tenant === 'string') setTenant(asked)
    if (typeof ctx?.udid === 'string') {
      const worker = WORKERS.find((id) => id === ctx.worker) ?? 'ios-simulator'
      setSelected(deviceKey(worker, asked, ctx.udid))
      setDrilled(true)
    }
  }, [panelContext, tenant, setTenant, setSelected])

  const keyOf = (d: Device) => deviceKey(d.worker, tenant, d.udid)
  const device = devices.find((d) => keyOf(d) === selected) ?? null
  const worker: WorkerId | undefined = device?.worker
  const api = useMemo(() => (worker ? new DeviceApi(host.iii, worker, tenant) : null), [host, worker, tenant])
  // A deleted or foreign selection falls back to the first booted device.
  useEffect(() => {
    if (loading || devices.length === 0 || device || isRemote) return
    // Its worker is restarting or failing: the device comes back with it.
    const its = selected ? parseDeviceKey(selected).worker : null
    if (its && (missing.includes(its) || problems.some((p) => p.worker === its))) return
    const first = devices.find(isBooted) ?? devices[0]
    setSelected(deviceKey(first.worker, tenant, first.udid))
  }, [loading, devices, device, isRemote, selected, missing, problems, tenant, setSelected])

  const iosRef = useRef(hasIos)
  iosRef.current = hasIos
  useEffect(
    () =>
      commands?.register([
        {
          id: 'new-simulator',
          title: 'New simulator',
          keywords: ['create', 'iphone', 'device'],
          enabled: () => iosRef.current,
          run: () => setCreating(true),
        },
      ]),
    [commands],
  )

  const { sources, devices: opened, coming } = remote.listed
  const sourceOf = (id: string) => sources.find((source) => source.id === id)
  // Tenants are ios-simulator's own: other computers know none.
  const others = remote.installed && tenant === DEFAULT_TENANT
  const far = others ? remoteRows(remote.listed, remote.models) : { running: [], coming: [], idle: [] }

  const openOne = chosen?.kind === 'open' ? opened.find((d) => d.id === chosen.id) : undefined
  const comingOne = chosen?.kind === 'open' ? coming.find((c) => c.id === chosen.id) : undefined
  const modelOne = chosen?.kind === 'model' ? remote.models.find((m) => modelKey(m) === kept) : undefined
  const remoteShown = openOne ?? comingOne ?? (modelOne && sourceOf(modelOne.source) ? modelOne : undefined)
  // One that was closed or put away isn't there any more: back to the list.
  const waited = chosen?.kind === 'open' && chosen.id === asked
  const listed = Boolean(openOne ?? comingOne)
  useEffect(() => {
    if (waited && listed) setAsked(null)
  }, [waited, listed])
  const gone = isRemote && remote.installed && !remote.asking && !remoteShown && !waited
  useEffect(() => {
    if (!gone) return
    setSelected(null)
    setDrilled(false)
  }, [gone, setSelected])

  const showRail = !narrow || !drilled || !(device || remoteShown)
  const showStage = !narrow || (drilled && Boolean(device || remoteShown))
  const back = narrow ? () => setDrilled(false) : undefined

  const open = (key: string) => {
    setSelected(key)
    setDrilled(true)
  }

  const localRow = (d: Device): Row => ({
    key: keyOf(d),
    platform: d.worker === 'android' ? 'android' : 'ios',
    label: d.name,
    description: [others && 'This machine', runtimeLabel(d.runtime), d.state, d.used_by?.chat.name]
      .filter(Boolean)
      .join(' · '),
    dot: deviceDot(d),
  })
  const running = [...devices.filter(isBooted).map(localRow), ...far.running]
  const idle = [...devices.filter((d) => !isBooted(d)).map(localRow), ...far.idle]
  // With devices of one place only, the list says what runs; with more, which kind each is.
  const groups: [string, Row[]][] = [
    ['Running', running],
    ['On their way', far.coming],
    ...(others && sources.length > 0 ? byPlatform(idle) : ([['Shut down', idle]] as [string, Row[]][])),
  ]
  const empty = groups.every(([, rows]) => rows.length === 0)
  const wrong = others
    ? sources
        .map((source) => ({ source, why: source.problem ?? remote.problems[source.id] }))
        .filter((one): one is { source: (typeof sources)[number]; why: string } => Boolean(one.why))
    : []

  const row = (one: Row) => (
    <ListItem
      key={one.key}
      selected={one.key === selected}
      aria-current={one.key === selected ? 'true' : undefined}
      leading={<Smartphone size={16} aria-hidden />}
      label={one.label}
      description={one.description}
      trailing={one.dot}
      onClick={() => open(one.key)}
    />
  )

  const chat = host.chat?.selectConversation
  return (
    <PageShell className="ios-ui-shell" ref={ref}>
      <PageHeader
        icon={<Smartphone size={16} aria-hidden />}
        title="Devices"
        description={
          tenant !== DEFAULT_TENANT
            ? `Tenant ${tenant}`
            : others && sources.length > 0
              ? `This machine, ${sources.map((source) => source.name).join(', ')}`
              : 'On the machine that runs their worker'
        }
        actions={
          <>
            {others ? (
              <IconButton label="Device sources" onClick={() => setSettings(true)}>
                <Cable size={16} aria-hidden />
              </IconButton>
            ) : null}
            {devices.length > 0 ? (
              <IconButton label="What the devices take" onClick={() => setStorage(true)}>
                <HardDrive size={16} aria-hidden />
              </IconButton>
            ) : null}
            <LiveBadge live={live} />
          </>
        }
        onClose={onRequestClose}
      />
      <PageBody side={panelSide} className="ios-ui-body">
        {showRail ? (
          <PageSidebar
            label="Devices"
            side={panelSide}
            narrow={narrow}
            collapsible
            resizable
            defaultWidth={280}
            storageKey="ios-simulator:rail"
            header={
              <div className="ios-ui-rail-head">
                <Eyebrow as="span">devices</Eyebrow>
                <span className="ios-ui-rail-actions">
                  {others && sources.length > 0 ? (
                    <IconButton
                      label={remote.asking ? 'Asking the sources' : 'Ask the sources again'}
                      disabled={remote.asking}
                      onClick={remote.askAgain}
                    >
                      <RefreshCw size={16} aria-hidden />
                    </IconButton>
                  ) : null}
                  {hasIos ? (
                    <IconButton label="New simulator" onClick={() => setCreating(true)}>
                      <Plus size={16} aria-hidden />
                    </IconButton>
                  ) : null}
                </span>
              </div>
            }
          >
            {hasIos || tenant !== DEFAULT_TENANT ? (
              <div className="ios-ui-tenant">
                <Selector
                  aria-label="Tenant"
                  value={tenant}
                  options={tenants.map((t) => ({
                    value: t,
                    label: t,
                    description: t === DEFAULT_TENANT ? 'This Mac' : undefined,
                  }))}
                  onChange={(next) => {
                    setTenant(next)
                    setSelected(null)
                  }}
                  query={tenantQuery}
                  onQueryChange={setTenantQuery}
                  onCreate={(name) => {
                    const slug = name.trim().toLowerCase()
                    if (!/^[a-z0-9][a-z0-9_-]{0,62}$/.test(slug)) return
                    setTenants((list) => (list.includes(slug) ? list : [...list, slug].sort()))
                    setTenant(slug)
                    setSelected(null)
                  }}
                  createOptionLabel={(q) => `Use tenant "${q.trim().toLowerCase()}"`}
                  searchPlaceholder="Find or add a tenant"
                />
              </div>
            ) : null}
            <div className="ios-ui-rail-scroll">
              {problems.map((p) => (
                <StatusPanel key={p.worker} variant="alert" role="alert" headline={p.headline} detail={p.detail} />
              ))}
              {wrong.map(({ source, why }) => (
                <StatusPanel
                  key={source.id}
                  variant="warn"
                  headline={`${source.name || source.id} can’t be used now`}
                  detail={why}
                />
              ))}
              {remote.problems[''] ? (
                <StatusPanel variant="warn" headline="Could not ask the sources" detail={remote.problems['']} />
              ) : null}
              {error ? (
                <StatusPanel variant="alert" role="alert" headline="Could not list the devices" detail={error} />
              ) : loading && empty ? (
                <div className="ios-ui-skeletons" aria-busy="true">
                  <Skeleton className="ios-ui-skeleton-row" />
                  <Skeleton className="ios-ui-skeleton-row" />
                  <Skeleton className="ios-ui-skeleton-row" />
                </div>
              ) : empty ? (
                <NoDevices
                  quiet={problems.length + wrong.length > 0}
                  text={
                    tenant !== DEFAULT_TENANT
                      ? `Tenant ${tenant} has no simulators yet.`
                      : hasIos
                        ? 'Create one, or install a runtime in Xcode.'
                        : workers.length > 0
                          ? "Make a virtual device in Android Studio's Device Manager."
                          : others
                            ? 'This machine has none. Add a source: a machine over SSH, a Simlock pool or Expo.'
                            : "The devices' worker isn't running."
                  }
                  action={
                    hasIos
                      ? { label: 'New simulator', onClick: () => setCreating(true) }
                      : others
                        ? { label: 'Add a source', onClick: () => setSettings(true) }
                        : undefined
                  }
                />
              ) : (
                <List>
                  {groups.map(([label, rows]) =>
                    rows.length > 0 ? (
                      <ListGroup key={label}>
                        <ListGroupLabel>{label}</ListGroupLabel>
                        {rows.map(row)}
                      </ListGroup>
                    ) : null,
                  )}
                </List>
              )}
            </div>
          </PageSidebar>
        ) : null}
        {showStage ? (
          <PageMain className="ios-ui-main">
            {openOne ? (
              <RemoteStage
                key={openOne.id}
                api={remote.api}
                device={openOne}
                source={sourceOf(openOne.source)}
                visible={visible}
                onBack={back}
                onOpenChat={chat ? (id) => chat(id) : undefined}
              />
            ) : comingOne ? (
              <ComingRemote
                coming={comingOne}
                source={sourceOf(comingOne.source)}
                onBack={back}
                onStop={() => void remote.api.close(comingOne).then(remote.refresh, remote.refresh)}
              />
            ) : modelOne && sourceOf(modelOne.source) ? (
              <OpenRemote
                key={kept}
                api={remote.api}
                model={modelOne}
                source={sourceOf(modelOne.source) as (typeof sources)[number]}
                onBack={back}
                onAsked={(id) => {
                  // Who chose another one since stays there.
                  if (keptNow.current === kept) {
                    setAsked(id)
                    setSelected(openKey(id))
                  }
                  remote.refresh()
                }}
              />
            ) : device && api ? (
              <Stage
                key={keyOf(device)}
                host={host}
                api={api}
                device={device}
                visible={visible}
                commands={commands}
                onBack={back}
                onDeleted={() => keptNow.current === kept && setSelected(null)}
              />
            ) : (
              <EmptyState
                icon={Smartphone}
                title="Pick a device"
                description="Choose one on the left to watch and drive it live."
              />
            )}
          </PageMain>
        ) : null}
      </PageBody>
      <StorageDialog host={host} workers={workers} tenant={tenant} open={storage} onOpenChange={setStorage} />
      {settings ? <WorkerConfigurationDialog configurationId="devices" onClose={() => setSettings(false)} /> : null}
      <CreateDeviceDialog
        api={ios}
        open={creating}
        onOpenChange={setCreating}
        onCreated={(udid, left) => {
          if (!left) open(deviceKey('ios-simulator', tenant, udid))
          refresh()
        }}
      />
    </PageShell>
  )
}
