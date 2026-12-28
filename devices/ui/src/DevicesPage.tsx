/**
 * The Devices page: what this server has open in its pools or waits for, beside
 * one live device. Narrow, it is the list first, then the device.
 */

import {
  EmptyState,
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
  Skeleton,
  StatusDot,
  StatusPanel,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useContainerNarrow, usePaneState, useWorkerLive } from '@iii-dev/console-ui/hooks'
import { Plus, Smartphone, X } from '@iii-workers/icons'
import { useEffect, useMemo, useState } from 'react'
import { type Coming, type Device, DevicesApi, type Listed, ON_CHANGED, progress, system } from './api'
import { OpenDevice } from './OpenDevice'
import { Stage } from './Stage'

const NOTHING: Listed = { sources: [], devices: [], coming: [] }

export function DevicesPage({
  host,
  panelSide = 'left',
  onRequestClose,
  paneId,
  tabId,
  commands,
}: { host: Host } & Partial<PageRenderProps>) {
  const api = useMemo(() => new DevicesApi(host.iii), [host])
  const [selected, setSelected] = usePaneState<string | null>(`devices:${paneId || tabId || 'default'}:device`, null)
  const [drilled, setDrilled] = useState(false)
  const [opening, setOpening] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const { ref, narrow } = useContainerNarrow()
  const { data, loading, error, live, refresh } = useWorkerLive({
    iii: host.iii,
    sources: [{ function_id: ON_CHANGED }],
    fetch: api.list,
    handlerId: 'iii::devices-ui::list',
  })
  const { sources, devices, coming } = data ?? NOTHING
  const device = devices.find((d) => d.id === selected) ?? null

  // One that is gone gives way to another, and the first one shows by itself.
  useEffect(() => {
    if (!device && devices.length > 0) setSelected(devices[0].id)
  }, [device, devices, setSelected])

  const usable = sources.some((source) => !source.problem)
  const wrong = sources.filter((source) => source.problem)
  useEffect(
    () =>
      commands?.register([
        {
          id: 'open-device',
          title: 'Open a device',
          keywords: ['simulator', 'emulator', 'iphone', 'android'],
          enabled: () => usable,
          run: () => setOpening(true),
        },
      ]),
    [commands, usable],
  )

  const stopWaiting = (one: Coming) =>
    api.close(one).then(
      () => refresh(),
      (err) => setProblem(errorMessage(err)),
    )

  const deviceRow = (d: Device) => (
    <ListItem
      key={d.id}
      selected={d.id === selected}
      aria-current={d.id === selected ? 'true' : undefined}
      leading={<Smartphone size={16} aria-hidden />}
      label={d.model}
      description={[system(d.platform, d.version), d.chat?.name].filter(Boolean).join(' · ')}
      trailing={<StatusDot tone="ok" aria-hidden />}
      onClick={() => {
        setSelected(d.id)
        setDrilled(true)
      }}
    />
  )
  const comingRow = (c: Coming) => (
    <div key={c.id} className="devices-ui-coming" role="status">
      <StatusDot tone={c.stage === 'failed' ? 'alert' : 'warn'} pulse={c.stage !== 'failed'} aria-hidden />
      <span className="devices-ui-coming-text">
        <span className="devices-ui-title">{c.model}</span>
        <span className="devices-ui-why">{progress(c)}</span>
      </span>
      <IconButton
        label={c.stage === 'failed' ? `Put away: ${c.model}` : `Stop waiting for ${c.model}`}
        onClick={() => void stopWaiting(c)}
      >
        <X size={16} aria-hidden />
      </IconButton>
    </div>
  )

  const list = () => {
    if (error) return <StatusPanel variant="alert" role="alert" headline="Could not list the devices" detail={error} />
    if (loading && !data)
      return (
        <div className="devices-ui-rows" aria-busy="true">
          <Skeleton className="devices-ui-row" />
          <Skeleton className="devices-ui-row" />
        </div>
      )
    if (sources.length === 0)
      return (
        <EmptyState
          compact
          icon={Smartphone}
          title="No pool yet"
          description="Add a Simlock pool in this page's settings: a computer that lends its simulators and emulators."
        />
      )
    if (devices.length + coming.length === 0 && usable)
      return (
        <EmptyState
          compact
          icon={Smartphone}
          title="Nothing open"
          description={`Devices come from ${sources.map((p) => p.name).join(', ')}.`}
          action={{ label: 'Open a device', onClick: () => setOpening(true) }}
        />
      )
    return (
      <List>
        {devices.length > 0 ? (
          <ListGroup>
            <ListGroupLabel>Open</ListGroupLabel>
            {devices.map(deviceRow)}
          </ListGroup>
        ) : null}
        {coming.length > 0 ? (
          <ListGroup>
            <ListGroupLabel>On their way</ListGroupLabel>
            {coming.map(comingRow)}
          </ListGroup>
        ) : null}
      </List>
    )
  }

  const chat = host.chat?.selectConversation
  return (
    <PageShell className="devices-ui-shell" ref={ref}>
      <PageHeader
        icon={<Smartphone size={16} aria-hidden />}
        title="Devices"
        description="Simulators and emulators of other computers"
        actions={<LiveBadge live={live} />}
        onClose={onRequestClose}
      />
      <PageBody side={panelSide} className="devices-ui-body">
        {!narrow || !drilled || !device ? (
          <PageSidebar
            label="Devices"
            side={panelSide}
            narrow={narrow}
            collapsible
            resizable
            defaultWidth={280}
            storageKey="devices:rail"
            header={
              <div className="devices-ui-rail-head">
                <Eyebrow as="span">devices</Eyebrow>
                <IconButton label="Open a device" disabled={!usable} onClick={() => setOpening(true)}>
                  <Plus size={16} aria-hidden />
                </IconButton>
              </div>
            }
          >
            <div className="devices-ui-rail">
              {problem ? <StatusPanel variant="alert" role="alert" headline={problem} /> : null}
              {wrong.map((source) => (
                <StatusPanel
                  key={source.id}
                  variant="warn"
                  headline={`${source.name || source.id} can’t be used`}
                  detail={source.problem}
                />
              ))}
              {list()}
            </div>
          </PageSidebar>
        ) : null}
        {!narrow || (drilled && device) ? (
          <PageMain className="devices-ui-main">
            {device ? (
              <Stage
                key={device.id}
                api={api}
                device={device}
                onBack={narrow ? () => setDrilled(false) : undefined}
                onOpenChat={chat ? (id) => chat(id) : undefined}
              />
            ) : (
              <EmptyState icon={Smartphone} title="No device open" description="An open device shows here, live." />
            )}
          </PageMain>
        ) : null}
      </PageBody>
      <OpenDevice api={api} sources={sources} open={opening} onOpenChange={setOpening} onAsked={refresh} />
    </PageShell>
  )
}
