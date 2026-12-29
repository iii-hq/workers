import {
  Badge,
  Button,
  Card,
  CardBody,
  CardHeader,
  Chip,
  ConfirmDialog,
  EmptyState,
  type Host,
  IconButton,
  Input,
  List,
  ListItem,
  PageBody,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  PageSidebar,
  SegmentedControl,
  Select,
  Skeleton,
  StatusDot,
  StatusPanel,
  Table,
  TableBody,
  TableCell,
  TableFrame,
  TableHead,
  TableHeader,
  TableRow,
  TableViewport,
  uiClasses,
} from '@iii-dev/console-ui'
import { type ReactNode, useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { errorMessage, formatBytes } from '@iii-dev/console-ui/format'
import { useCopyFlash, useWorkerLive } from '@iii-dev/console-ui/hooks'
import { Activity, Check, Copy, ExternalLink, Globe, Laptop, QrCode, Radio, RefreshCw, Send, SlidersHorizontal as Sliders, Square, User } from '@iii-workers/icons'

type Props = PageRenderProps & { host: Host }

type Mode = 'serve' | 'funnel'

type Route = { mode: Mode; host: string; port: number; path: string; target: string; url: string }

type Status = {
  installed: boolean
  version?: string | null
  backend_state?: string | null
  online: boolean
  hostname?: string | null
  dns_name?: string | null
  magic_dns_suffix?: string | null
  tailnet?: string | null
  tailscale_ips: string[]
  health: string[]
  funnel_allowed: boolean
  peer_count: number
  online_peer_count: number
  ingress_node_count: number
  exit_node?: string | null
  routes: Route[]
  error?: string | null
}

type Configuration = { allow_funnel: boolean; default_https_port: number; console_url: string }

type Share = {
  stage: 'authorization_required' | 'ready'
  mode: Mode
  public: boolean
  url: string
  qr_svg: string
  authorization_url?: string | null
  target: string
  https_port: number
  path: string
}

type Peer = {
  id: string
  hostname: string
  dns_name: string
  os?: string | null
  tailscale_ips: string[]
  online: boolean
  active: boolean
  exit_node: boolean
  exit_node_option: boolean
  tags: string[]
  last_seen?: string | null
  relay?: string | null
  rx_bytes: number
  tx_bytes: number
  taildrop_target: boolean
  ingress: boolean
}

type Ping = { target: string; direct: boolean; replies: { via: string; latency_ms?: number | null }[] }

type Netcheck = {
  udp: boolean
  ipv4: boolean
  ipv6: boolean
  mapping_varies_by_dest_ip?: boolean | null
  upnp?: boolean | null
  pmp?: boolean | null
  pcp?: boolean | null
  preferred_derp?: number | null
  region_latency_ms: { region: number; latency_ms: number }[]
  global_v4?: string | null
  global_v6?: string | null
  captive_portal?: boolean | null
}

type DnsStatus = {
  magic_dns: boolean
  magic_dns_suffix?: string | null
  resolvers: string[]
  search_domains: string[]
  split_dns_routes: { domain: string; resolvers: string[] }[]
  cert_domains: string[]
}

type Prefs = {
  accept_routes: boolean
  accept_dns: boolean
  exit_node_allow_lan_access: boolean
  ssh: boolean
  webclient: boolean
  shields_up: boolean
  hostname?: string | null
  advertise_routes: string[]
  advertise_exit_node: boolean
  auto_update_apply: boolean
}

type ExitNodes = { exit_nodes: Peer[]; current?: string | null }

type FileTarget = { ip: string; name: string }

type SectionData = {
  peers?: Peer[]
  hiddenIngress?: number
  dns?: DnsStatus
  exitNodes?: ExitNodes
  prefs?: Prefs
  fileTargets?: FileTarget[]
}

type Account = { id: string; account: string; tailnet: string; nickname?: string | null; selected: boolean }

type LockStatus = { enabled: boolean; node_key?: string | null; node_signed?: boolean | null }

type Version = { version: string; long?: string | null; os_variant?: string | null; upstream?: string | null }

type Section = 'overview' | 'share' | 'devices' | 'network' | 'settings' | 'files' | 'account'

const sections: { id: Section; label: string; description: string; icon: (props: { className?: string }) => ReactNode }[] = [
  { id: 'overview', label: 'Overview', description: 'This device on the tailnet', icon: Globe },
  { id: 'share', label: 'Share', description: 'Links, QR codes, routes', icon: QrCode },
  { id: 'devices', label: 'Devices', description: 'Peers, ping, paths', icon: Laptop },
  { id: 'network', label: 'Network', description: 'Exit node, DNS, netcheck', icon: Radio },
  { id: 'settings', label: 'Settings', description: 'Node preferences', icon: Sliders },
  { id: 'files', label: 'Files', description: 'Taildrop, certificates', icon: Send },
  { id: 'account', label: 'Account', description: 'Accounts, client, lock', icon: User },
]

const modeOptions = [
  { value: 'serve' as const, label: 'Tailnet only', icon: false as const },
  { value: 'funnel' as const, label: 'Public internet', icon: false as const },
]

const conflictOptions = [
  { value: 'skip', label: 'Skip existing files' },
  { value: 'overwrite', label: 'Overwrite existing files' },
  { value: 'rename', label: 'Rename incoming files' },
]

const BACKEND_STATE_LABEL: Record<string, string> = {
  NeedsLogin: 'Needs sign-in',
  NeedsMachineAuth: 'Needs device approval',
  Starting: 'Starting',
  Stopped: 'Stopped',
  NoState: 'Not running',
}

function backendStateLabel(state: string | null | undefined): string {
  if (!state) return 'Not running'
  return BACKEND_STATE_LABEL[state] ?? state
}

function qrDataUrl(svg: string) {
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`
}

function yesNo(value: boolean | null | undefined) {
  if (value == null) return 'unknown'
  return value ? 'yes' : 'no'
}

function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <label className={uiClasses.field}>
      <span className={uiClasses.fieldLabel}>{label}</span>
      {children}
      {hint ? <span className={uiClasses.fieldDescription}>{hint}</span> : null}
    </label>
  )
}

function SectionCard({ title, actions, children, className }: { title: ReactNode; actions?: ReactNode; children: ReactNode; className?: string }) {
  return (
    <Card className={className ? `ts-card ${className}` : 'ts-card'}>
      <CardHeader className="ts-card-header">
        <span className="ts-card-title">{title}</span>
        {actions}
      </CardHeader>
      <CardBody className="ts-card-body">{children}</CardBody>
    </Card>
  )
}

function LoadingRows({ rows = 3 }: { rows?: number }) {
  return (
    <div className="ts-skeletons" aria-busy="true" aria-label="Loading">
      {Array.from({ length: rows }, (_, i) => (
        <Skeleton key={i} className="ts-skeleton" />
      ))}
    </div>
  )
}

export function TailscalePage({ host, onRequestClose, panelSide, commands }: Props) {
  const [section, setSection] = useState<Section>('overview')
  const id = useId().replace(/[^a-z0-9]/gi, '')
  const [working, setBusy] = useState(false)
  const [actionError, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [loginUrl, setLoginUrl] = useState<string | null>(null)
  const [includeIngress, setIncludeIngress] = useState(false)
  const [, setTick] = useState(0)

  const call = useCallback(
    <T,>(fn: string, payload: Record<string, unknown> = {}, timeoutMs = 60_000) =>
      host.iii.call<T>(fn, payload, { timeoutMs }),
    [host],
  )

  // Status includes route targets and the configuration includes raw Serve data.
  const overview = useWorkerLive({
    iii: host.iii,
    handlerId: `iii::tailscale-ui::status-${id}`,
    sources: [],
    fetch: () => Promise.all([call<Status>('tailscale::status'), call<Configuration>('tailscale::configuration')]),
  })
  const [status, configuration] = overview.data ?? [null, null]
  const { loading: refreshing, readAt: updatedAt, refresh: reloadStatus } = overview
  const active = section === 'devices' || section === 'network' || section === 'files' || section === 'settings'
  const read = active && overview.fresh && status ? section : null
  const devices = useWorkerLive<SectionData | null>({
    iii: host.iii,
    handlerId: `iii::tailscale-ui::devices-${id}`,
    sources: [],
    remember: read === 'devices' ? ['tailscale', read, status?.tailnet ?? null, status?.dns_name ?? null,
      status?.tailscale_ips ?? [], includeIngress] : undefined,
    fetch: async () => {
      if (read !== 'devices') return null
      const result = await call<{ peers: Peer[]; hidden_ingress_count: number }>('tailscale::peers::list', {
        include_ingress: includeIngress,
      })
      return { peers: result.peers, hiddenIngress: result.hidden_ingress_count }
    },
  })
  const [local, setLocal] = useState<{
    section: Section
    device: Status
    data: SectionData | null
    error: string | null
  } | null>(null)
  const [reload, setReload] = useState(0)
  const reloadLocal = useCallback(() => setReload((n) => n + 1), [])
  const reloadSection = read === 'devices' ? devices.refresh : reloadLocal
  // Preferences, DNS and exit node choices belong to this view only.
  // biome-ignore lint/correctness/useExhaustiveDependencies: reload repeats the current section read
  useEffect(() => {
    setLocal(null)
    if (!status || !read || read === 'devices') return
    let closed = false
    const load = async (): Promise<SectionData> => {
      switch (read) {
        case 'network': {
          const [dns, exitNodes] = await Promise.all([
            call<DnsStatus>('tailscale::dns::status'),
            call<ExitNodes>('tailscale::exit-node::list'),
          ])
          return { dns, exitNodes }
        }
        case 'files': {
          const [dns, files] = await Promise.all([
            call<DnsStatus>('tailscale::dns::status'),
            call<{ targets: FileTarget[] }>('tailscale::file::targets'),
          ])
          return { dns, fileTargets: files.targets }
        }
        case 'settings': {
          // The full answer also has a control server URL and sign-in state.
          const prefs = await call<Prefs>('tailscale::prefs::get')
          return { prefs: {
            accept_routes: prefs.accept_routes, accept_dns: prefs.accept_dns, shields_up: prefs.shields_up,
            ssh: prefs.ssh, advertise_exit_node: prefs.advertise_exit_node,
            exit_node_allow_lan_access: prefs.exit_node_allow_lan_access,
            auto_update_apply: prefs.auto_update_apply, webclient: prefs.webclient,
            hostname: prefs.hostname, advertise_routes: prefs.advertise_routes,
          } }
        }
      }
    }
    void load().then(
      (data) => {
        if (!closed) setLocal({ section: read, device: status, data, error: null })
      },
      (cause) => {
        if (!closed) setLocal({ section: read, device: status, data: null, error: errorMessage(cause) })
      },
    )
    return () => { closed = true }
  }, [call, read, status, reload])
  const current = local && local.section === read && local.device === status ? local : null
  const details = read === 'devices' ? devices : {
    data: current?.data, error: current?.error, fresh: !!current?.data, loading: !current,
  }
  const { peers = null, hiddenIngress = 0, dns = null, exitNodes = null, prefs = null, fileTargets = null } = details.data ?? {}
  const [accountsFresh, setAccountsFresh] = useState(false)
  const ready = overview.fresh && !overview.error && (!active || (details.fresh && !!details.data && !details.error))
  const updating = !ready || (section === 'account' && !accountsFresh)
  const busy = working || !ready || refreshing || (active && details.loading)
  const error = actionError ?? overview.error ?? (active ? details.error : null)
  const refresh = useCallback(() => {
    setError(null)
    reloadStatus()
  }, [reloadStatus])

  useEffect(() => {
    if (updatedAt === null) return
    const timer = window.setInterval(() => setTick((t) => t + 1), 15_000)
    return () => window.clearInterval(timer)
  }, [updatedAt])

  const updatedLabel = (() => {
    if (updatedAt === null) return null
    const seconds = Math.max(0, Math.round((Date.now() - updatedAt) / 1000))
    if (seconds < 10) return 'updated just now'
    if (seconds < 60) return `updated ${seconds}s ago`
    return `updated ${Math.round(seconds / 60)} min ago`
  })()

  const act = useCallback(
    async (work: () => Promise<string | null | undefined>) => {
      if (busy) return
      setBusy(true)
      setError(null)
      setNotice(null)
      try {
        const message = await work()
        if (message) setNotice(message)
        refresh()
      } catch (cause) {
        setError(errorMessage(cause))
      } finally {
        setBusy(false)
      }
    },
    [busy, refresh],
  )

  const online = status?.online ?? false
  const needsLogin = status?.backend_state === 'NeedsLogin'

  const connect = useCallback(
    () =>
      act(async () => {
        const result = await call<{ connected: boolean; authorization_url?: string | null }>('tailscale::connect')
        setLoginUrl(result.authorization_url ?? null)
        return result.connected ? 'Connected to the tailnet.' : null
      }),
    [act, call],
  )

  const disconnect = useCallback(
    () =>
      act(async () => {
        await call('tailscale::disconnect')
        return 'Disconnected from the tailnet.'
      }),
    [act, call],
  )

  const connectionLabel = !status
    ? 'Checking'
    : !status.installed
      ? 'Tailscale CLI not found'
      : online
        ? 'Connected'
        : backendStateLabel(status.backend_state)

  const [savedShare, setShare] = useState<Share | null>(null)
  const [mode, setMode] = useState<Mode>('serve')
  const [portDraft, setPort] = useState<string>()
  const port = portDraft ?? String(configuration?.default_https_port ?? 443)
  const [path, setPath] = useState('/')
  const [target, setTarget] = useState('')
  const [confirming, setConfirming] = useState(false)
  const [stoppingRoute, setStoppingRoute] = useState<string | null>(null)

  const funnelLocked = mode === 'funnel' && configuration !== null && !configuration.allow_funnel
  const canCreate = online && !busy && !funnelLocked && Number.isInteger(Number(port)) && Number(port) > 0
  const authorizationRequired = savedShare?.stage === 'authorization_required'
  const sharedRoute = savedShare?.stage === 'ready' && overview.fresh && !refreshing && !overview.error && !status?.error
    ? status?.routes.find((route) =>
      route.url === savedShare.url && route.host === new URL(savedShare.url).hostname &&
      route.mode === savedShare.mode && route.target === savedShare.target &&
      route.port === savedShare.https_port && route.path === savedShare.path)
    : undefined
  const share = authorizationRequired || sharedRoute ? savedShare : null
  const routeLive = !!sharedRoute && !busy

  const createShare = useCallback(
    (confirmPublic: boolean) =>
      act(async () => {
        const custom = target.trim()
        const payload = {
          mode,
          https_port: Number(port),
          path,
          confirm_public: mode === 'funnel' && confirmPublic,
          ...(custom ? { target: custom } : {}),
        }
        const next = await call<Share>(custom ? 'tailscale::serve::add' : 'tailscale::share', payload)
        setShare(next)
        return null
      }),
    [act, call, mode, port, path, target],
  )

  const requestShare = useCallback(() => {
    if (mode === 'funnel') setConfirming(true)
    else void createShare(false)
  }, [mode, createShare])

  const stopRoute = useCallback(
    (route: Route) =>
      act(async () => {
        const key = `${route.host}:${route.port}${route.path}`
        setStoppingRoute(key)
        let restoreError: string | null | undefined
        try {
          const own = route === sharedRoute
          const result = await call<{ restore_error?: string | null }>(own ? 'tailscale::share::stop' : 'tailscale::serve::remove', {
            mode: route.mode,
            https_port: route.port,
            path: route.path,
          })
          restoreError = result?.restore_error
          if (own) setShare(null)
        } finally {
          setStoppingRoute(null)
        }
        if (route.mode !== 'funnel') return 'Route stopped.'
        return restoreError ? `Public access removed; ${restoreError}` : 'Public access removed; the tailnet route stays.'
      }),
    [act, call, sharedRoute],
  )

  const stopShare = useCallback(() => {
    if (routeLive && sharedRoute) void stopRoute(sharedRoute)
  }, [routeLive, sharedRoute, stopRoute])

  const { state: copyState, copy } = useCopyFlash(share?.url ?? '', 1600)
  const copyLink = useCallback(() => {
    if (routeLive) copy()
  }, [routeLive, copy])
  const openLink = useCallback(() => {
    if (routeLive && share) window.open(share.url, '_blank', 'noopener')
  }, [routeLive, share])

  const [onlineOnly, setOnlineOnly] = useState(false)
  const [pings, setPings] = useState<Record<string, Ping | 'pending' | string>>({})

  const toggleIngress = () => setIncludeIngress((previous) => !previous)

  const pingPeer = useCallback(
    async (peer: Peer) => {
      setPings((prev) => ({ ...prev, [peer.id]: 'pending' }))
      try {
        const result = await call<Ping>('tailscale::ping', { target: peer.dns_name || peer.tailscale_ips[0], count: 3 })
        setPings((prev) => ({ ...prev, [peer.id]: result }))
      } catch (cause) {
        setPings((prev) => ({ ...prev, [peer.id]: errorMessage(cause) }))
      }
    },
    [call],
  )

  const [netcheck, setNetcheck] = useState<Netcheck | null>(null)
  const [exitDraft, setExitChoice] = useState<string>()
  const exitChoice = exitDraft ?? exitNodes?.current ?? ''
  const [suggestion, setSuggestion] = useState<string | null>(null)

  const runNetcheck = useCallback(
    () =>
      act(async () => {
        setNetcheck(await call<Netcheck>('tailscale::netcheck', {}, 90_000))
        return null
      }),
    [act, call],
  )

  const applyExitNode = useCallback(
    () =>
      act(async () => {
        await call('tailscale::exit-node::set', { exit_node: exitChoice })
        setExitChoice((draft) => draft === exitDraft ? undefined : draft)
        return exitChoice ? `Routing internet traffic through ${exitChoice}.` : 'Exit node cleared.'
      }),
    [act, call, exitChoice, exitDraft],
  )

  const suggestExitNode = useCallback(
    () =>
      act(async () => {
        const result = await call<{ suggestion?: string | null; message: string }>('tailscale::exit-node::suggest')
        setSuggestion(result.suggestion ?? result.message)
        if (result.suggestion) setExitChoice((draft) => draft === exitDraft ? result.suggestion ?? undefined : draft)
        return null
      }),
    [act, call, exitDraft],
  )

  const [hostname, setHostnameDraft] = useState<string>()
  const [routes, setRoutesDraft] = useState<string>()
  const hostnameDraft = hostname ?? prefs?.hostname ?? ''
  const routesDraft = routes ?? prefs?.advertise_routes.join(', ') ?? ''

  const setPref = useCallback(
    (patch: Record<string, unknown>, message: string) =>
      act(async () => {
        await call<Prefs>('tailscale::prefs::set', patch)
        if ('hostname' in patch) setHostnameDraft((draft) => draft === hostname ? undefined : draft)
        if ('advertise_routes' in patch) setRoutesDraft((draft) => draft === routes ? undefined : draft)
        return message
      }),
    [act, call, hostname, routes],
  )

  const [sendPath, setSendPath] = useState('')
  const [sendTarget, setSendTarget] = useState<string | undefined>(undefined)
  const [receiveDir, setReceiveDir] = useState('')
  const [conflict, setConflict] = useState('skip')
  const [chosenDomain, setCertDomain] = useState<string>()
  const certDomain = chosenDomain ?? (details.fresh ? dns?.cert_domains[0] : undefined)
  const [certDir, setCertDir] = useState('')

  const sendFile = useCallback(
    () =>
      act(async () => {
        const result = await call<{ output: string }>('tailscale::file::send', {
          paths: [sendPath.trim()],
          target: sendTarget,
        })
        return result.output || `Sent ${sendPath.trim()} to ${sendTarget}.`
      }),
    [act, call, sendPath, sendTarget],
  )

  const receiveFiles = useCallback(
    () =>
      act(async () => {
        const result = await call<{ output: string }>('tailscale::file::receive', {
          directory: receiveDir.trim(),
          conflict,
        })
        return result.output || `Inbox moved into ${receiveDir.trim()}.`
      }),
    [act, call, receiveDir, conflict],
  )

  const fetchCert = useCallback(
    () =>
      act(async () => {
        const dir = certDir.trim().replace(/\/$/, '')
        const result = await call<{ cert_file: string; key_file: string }>(
          'tailscale::cert',
          { domain: certDomain, cert_file: `${dir}/${certDomain}.crt`, key_file: `${dir}/${certDomain}.key` },
          120_000,
        )
        return `Wrote ${result.cert_file} and ${result.key_file}.`
      }),
    [act, call, certDomain, certDir],
  )

  const [accounts, setAccounts] = useState<Account[] | null>(null)
  const [lock, setLock] = useState<LockStatus | null>(null)
  const [version, setVersion] = useState<Version | null>(null)

  const accountRequest = useRef(0)
  const loadAccount = useCallback(async () => {
    const request = ++accountRequest.current
    setAccountsFresh(false)
    setError(null)
    try {
      const [nextAccounts, nextLock, nextVersion] = await Promise.all([
        call<{ accounts: Account[] }>('tailscale::accounts::list'),
        call<LockStatus>('tailscale::lock::status'),
        call<Version>('tailscale::version', { check_upstream: true }),
      ])
      if (request !== accountRequest.current) return
      setAccountsFresh(true)
      setAccounts(nextAccounts.accounts)
      setLock(nextLock)
      setVersion(nextVersion)
    } catch (cause) {
      if (request === accountRequest.current) setError(errorMessage(cause))
    }
  }, [call])

  useEffect(() => {
    if (section !== 'account') return
    void loadAccount()
    return () => {
      accountRequest.current++
      setAccountsFresh(false)
    }
  }, [section, loadAccount])

  const switchAccount = useCallback(
    (id: string) =>
      act(async () => {
        const result = await call<{ accounts: Account[] }>('tailscale::accounts::switch', { account: id })
        setAccounts(result.accounts)
        return 'Switched account.'
      }),
    [act, call],
  )

  const login = useCallback(
    () =>
      act(async () => {
        const result = await call<{ authorization_url?: string | null; connected: boolean }>('tailscale::login', {}, 60_000)
        setLoginUrl(result.authorization_url ?? null)
        return result.authorization_url ? 'Open the sign-in page to finish.' : 'Signed in.'
      }),
    [act, call],
  )

  const logout = useCallback(
    () =>
      act(async () => {
        await call('tailscale::logout')
        return 'Logged out; the next connect needs a sign-in.'
      }),
    [act, call],
  )

  const updateClient = useCallback(
    (dryRun: boolean) =>
      act(async () => {
        const result = await call<{ output: string }>('tailscale::update', { dry_run: dryRun }, 300_000)
        return result.output
      }),
    [act, call],
  )

  const bugreport = useCallback(
    () =>
      act(async () => {
        const result = await call<{ report_id: string; output: string }>('tailscale::bugreport', {}, 60_000)
        return result.report_id ? `Bug report ${result.report_id}` : result.output
      }),
    [act, call],
  )

  useEffect(
    () =>
      commands?.register([
        { id: 'refresh', title: 'Refresh status', run: () => void refresh() },
        { id: 'create', title: 'Create link', enabled: () => canCreate, run: () => { setSection('share'); requestShare() } },
        { id: 'copy', title: 'Copy link', enabled: () => routeLive, run: () => void copyLink() },
        { id: 'open', title: 'Open link in a browser tab', enabled: () => routeLive, run: openLink },
        { id: 'stop', title: 'Stop route', enabled: () => routeLive, run: stopShare },
        ...sections.map((s) => ({
          id: `section-${s.id}`,
          title: s.label,
          detail: s.description,
          run: () => setSection(s.id),
        })),
      ]),
    [commands, refresh, requestShare, copyLink, openLink, stopShare, canCreate, routeLive],
  )

  const visiblePeers = useMemo(() => (peers ?? []).filter((peer) => !onlineOnly || peer.online), [peers, onlineOnly])

  const exitOptions = useMemo(
    () => [
      { value: '', label: 'No exit node' },
      { value: 'auto:any', label: 'Best available (auto)' },
      ...(exitNodes?.exit_nodes ?? []).map((peer) => ({ value: peer.dns_name, label: `${peer.hostname} · ${peer.dns_name}` })),
    ],
    [exitNodes],
  )

  const sendOptions = useMemo(() => (fileTargets ?? []).map((t) => ({ value: t.name, label: `${t.name} · ${t.ip}` })), [fileTargets])

  const certOptions = useMemo(() => (dns?.cert_domains ?? []).map((d) => ({ value: d, label: d })), [dns])

  const sectionMeta = (id: Section): ReactNode => {
    switch (id) {
      case 'overview':
        return status?.exit_node ? <Chip tone="accent">exit node</Chip> : null
      case 'share':
        return status?.routes.length ? <Chip tone="neutral">{status.routes.length}</Chip> : null
      case 'devices':
        return status?.peer_count ? (
          <Chip tone="neutral">
            {status.online_peer_count}/{status.peer_count}
          </Chip>
        ) : null
      case 'network':
        return status?.exit_node ? <Chip tone="accent">exit</Chip> : null
      default:
        return null
    }
  }

  const prefRow = (label: string, value: boolean, key: string) => (
    <div className="ts-pref">
      <span className="ts-pref-label">{label}</span>
      <Chip tone={value ? 'success' : 'neutral'}>{value ? 'On' : 'Off'}</Chip>
      <Button variant="pill" size="sm" disabled={busy} onClick={() => void setPref({ [key]: !value }, `${label}: ${value ? 'off' : 'on'}.`)}>
        {value ? 'Turn off' : 'Turn on'}
      </Button>
    </div>
  )

  const routesTable = (
    <SectionCard title="Active routes" actions={<Chip tone="neutral">{status?.routes.length ?? 0}</Chip>}>
      {status?.routes.length ? (
        <TableViewport>
          <TableFrame>
            <Table density="compact">
              <TableHeader>
                <TableRow>
                  <TableHead>Visibility</TableHead>
                  <TableHead>URL</TableHead>
                  <TableHead>Target</TableHead>
                  <TableHead className="ts-row-actions-head">
                    <span className="ts-visually-hidden">Actions</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {status.routes.map((route) => {
                  const key = `${route.host}:${route.port}${route.path}`
                  return (
                    <TableRow key={key}>
                      <TableCell>{route.mode === 'funnel' ? 'Public' : 'Tailnet'}</TableCell>
                      <TableCell className="ts-mono">{route.url}</TableCell>
                      <TableCell className="ts-mono">{route.target}</TableCell>
                      <TableCell className="ts-row-actions">
                        <IconButton
                          label={route.mode === 'funnel' ? `Remove public access from ${route.url}` : `Stop ${route.url}`}
                          variant="ghost"
                          disabled={busy || stoppingRoute !== null}
                          onClick={() => void stopRoute(route)}
                        >
                          <Square size={16} className={stoppingRoute === key ? uiClasses.spin : undefined} />
                        </IconButton>
                      </TableCell>
                    </TableRow>
                  )
                })}
              </TableBody>
            </Table>
          </TableFrame>
        </TableViewport>
      ) : (
        <EmptyState icon={QrCode} title="No routes published" description="Create a link above to publish the ADE or any local service. Routes the worker did not create are never reset." />
      )}
    </SectionCard>
  )

  const content = (() => {
    switch (section) {
      case 'overview':
        return (
          <>
            <SectionCard
              title={
                <>
                  <StatusDot tone={online ? 'accent' : 'warn'} pulse={online} />
                  Connection
                </>
              }
              actions={<Badge variant={online ? 'ok' : 'warn'}>{connectionLabel}</Badge>}
            >
              {status ? (
                <dl className="ts-facts ts-facts-grid">
                  <div>
                    <dt>Device</dt>
                    <dd>{status.hostname ?? '–'}</dd>
                  </div>
                  <div>
                    <dt>Tailnet</dt>
                    <dd>{status.tailnet ?? '–'}</dd>
                  </div>
                  <div>
                    <dt>MagicDNS</dt>
                    <dd className="ts-mono">{status.dns_name ?? '–'}</dd>
                  </div>
                  <div>
                    <dt>Tailscale IPs</dt>
                    <dd className="ts-mono">{status.tailscale_ips.length ? status.tailscale_ips.join(' · ') : '–'}</dd>
                  </div>
                  <div>
                    <dt>Devices</dt>
                    <dd>{status.peer_count ? `${status.online_peer_count} of ${status.peer_count} online` : 'none'}</dd>
                  </div>
                  <div>
                    <dt>Exit node</dt>
                    <dd>{status.exit_node ?? 'none'}</dd>
                  </div>
                  <div>
                    <dt>Version</dt>
                    <dd className="ts-mono">{status.version ?? '–'}</dd>
                  </div>
                  <div>
                    <dt>Funnel</dt>
                    <dd>
                      {status.funnel_allowed ? 'Enabled for this node' : 'Not enabled for this node'}
                      {configuration && !configuration.allow_funnel ? ' · locked in the worker configuration' : ''}
                    </dd>
                  </div>
                  {status.health.length ? (
                    <div className="ts-facts-wide">
                      <dt>Health</dt>
                      <dd>{status.health.join(' · ')}</dd>
                    </div>
                  ) : null}
                </dl>
              ) : (
                <LoadingRows rows={4} />
              )}
              {loginUrl ? (
                <StatusPanel variant="info" headline="This node needs a Tailscale sign-in" detail="Open the sign-in page, finish the login, then connect again." />
              ) : needsLogin ? (
                <StatusPanel variant="info" headline="This device is signed out" detail="Sign in to add it to a tailnet; the sign-in page opens in a new tab." />
              ) : null}
              <div className="ts-actions">
                {status?.installed && !online && (
                  <Button variant="primary" disabled={busy} data-autofocus="" onClick={() => void (needsLogin ? login() : connect())}>
                    {working ? 'Working…' : needsLogin ? 'Sign in to Tailscale' : 'Connect to tailnet'}
                  </Button>
                )}
                {loginUrl && (
                  <Button variant="pill" onClick={() => window.open(loginUrl, '_blank', 'noopener')}>
                    Open Tailscale sign-in
                  </Button>
                )}
                {online && (
                  <Button variant="pill" disabled={busy} onClick={() => void disconnect()}>
                    {working ? 'Working…' : 'Disconnect from tailnet'}
                  </Button>
                )}
              </div>
            </SectionCard>
            {routesTable}
          </>
        )
      case 'share':
        return (
          <>
            <div className="ts-columns">
              <SectionCard title="Publish">
                <SegmentedControl variant="radio" aria-label="Visibility" value={mode} onChange={setMode} options={modeOptions} />
                <div className="ts-fields">
                  <Field label="HTTPS port">
                    <Input value={port} onChange={setPort} inputMode="numeric" aria-label="HTTPS port" />
                  </Field>
                  <Field label="Path">
                    <Input value={path} onChange={setPath} aria-label="Path" />
                  </Field>
                </div>
                <Field label="What to publish" hint="Empty publishes the ADE. Otherwise a local port, a loopback URL, or an absolute directory.">
                  <Input value={target} onChange={setTarget} placeholder={configuration?.console_url ? `${configuration.console_url} (the ADE)` : 'the ADE'} aria-label="Target" />
                </Field>
                <p className="ts-note">
                  {mode === 'serve'
                    ? 'Opens on any of your devices that are signed into this tailnet (phone or laptop with the Tailscale app), with no extra login. Each request carries Tailscale identity headers.'
                    : 'For devices that are not on your tailnet. Anyone with the link can open it; Funnel uses port 443, 8443, or 10000 and carries no identity headers.'}
                </p>
                {funnelLocked && (
                  <StatusPanel variant="warn" headline="Funnel is locked" detail="Set allow_funnel to true in the tailscale worker configuration to publish anything publicly." />
                )}
                <div className="ts-actions">
                  <Button variant="primary" disabled={!canCreate} data-autofocus="" onClick={requestShare}>
                    {working ? 'Working…' : mode === 'funnel' ? 'Create public link…' : 'Create link'}
                  </Button>
                </div>
              </SectionCard>

              <SectionCard
                className="ts-link-card"
                title={
                  <>
                    <QrCode size={16} />
                    {!share ? 'Link' : authorizationRequired ? 'Public link not available yet' : 'Open on another device'}
                  </>
                }
                actions={
                  share ? (
                    <Chip tone={share.public ? 'danger' : authorizationRequired ? 'warning' : 'neutral'}>
                      {authorizationRequired ? 'Admin step' : share.public ? 'Public' : 'Tailnet'}
                    </Chip>
                  ) : null
                }
              >
                {!share ? (
                  <EmptyState icon={QrCode} title="No link yet" description="Create a link to see it here with a QR code for a phone." />
                ) : authorizationRequired ? (
                  <>
                    <StatusPanel
                      variant="warn"
                      headline="Your tailnet does not allow Funnel on this device"
                      detail="Tailscale requires a tailnet admin to allow it once. Open Tailscale, approve Funnel for this device, then check again. If the link is only for your own devices, use Tailnet only instead; it needs no approval."
                    />
                    <div className="ts-actions">
                      <Button variant="primary" disabled={busy} onClick={() => window.open(share.url, '_blank', 'noopener')}>
                        Approve in Tailscale
                      </Button>
                      <Button variant="pill" disabled={busy} onClick={() => void createShare(true)}>
                        {working ? 'Checking…' : 'Check again'}
                      </Button>
                      <Button
                        variant="pill"
                        onClick={() => {
                          setShare(null)
                          setMode('serve')
                        }}
                      >
                        Use Tailnet only
                      </Button>
                    </div>
                  </>
                ) : (
                  <div className="ts-link-body">
                    <img className="ts-qr" alt={`QR code for ${share.url}`} src={qrDataUrl(share.qr_svg)} />
                    <code className="ts-url">{share.url}</code>
                    <p className="ts-note">
                      {share.public ? 'Opens for anyone with the link.' : 'Opens on any device signed into your tailnet; other devices are refused by Tailscale.'} Proxies{' '}
                      <span className="ts-mono">{share.target}</span>.
                    </p>
                    <div className="ts-actions">
                      <IconButton label={copyState === 'copied' ? 'Copied' : copyState === 'failed' ? 'Copy failed' : 'Copy link'} variant="ghost" disabled={!routeLive} onClick={copyLink}>
                        {copyState === 'copied' ? <Check size={16} /> : <Copy size={16} />}
                      </IconButton>
                      <IconButton label="Open link in a browser tab" variant="ghost" disabled={!routeLive} onClick={openLink}>
                        <ExternalLink size={16} />
                      </IconButton>
                      <IconButton label="Stop route" variant="ghost" disabled={!routeLive} onClick={stopShare}>
                        <Square size={16} />
                      </IconButton>
                    </div>
                  </div>
                )}
              </SectionCard>
            </div>
            {routesTable}
          </>
        )
      case 'devices':
        return (
          <SectionCard
            title="Devices on the tailnet"
            actions={
              <div className="ts-actions">
                <Button variant="pill" size="sm" onClick={() => setOnlineOnly((v) => !v)}>
                  {onlineOnly ? 'Show all' : 'Online only'}
                </Button>
                {(hiddenIngress > 0 || includeIngress) && (
                  <Button variant="pill" size="sm" onClick={toggleIngress}>
                    {includeIngress ? 'Hide Funnel relays' : `Show ${hiddenIngress} Funnel relays`}
                  </Button>
                )}
                <IconButton label="Reload devices" variant="ghost" onClick={reloadSection}>
                  <RefreshCw size={16} />
                </IconButton>
              </div>
            }
          >
            {peers === null ? (
              <LoadingRows rows={4} />
            ) : visiblePeers.length === 0 ? (
              <EmptyState
                icon={Laptop}
                title={onlineOnly ? 'No devices online' : 'No other devices'}
                description={
                  hiddenIngress > 0
                    ? `${hiddenIngress} Tailscale Funnel relay nodes are hidden; they are infrastructure, not your devices.`
                    : 'Devices appear here once they join your tailnet.'
                }
                action={onlineOnly ? { label: 'Show all', onClick: () => setOnlineOnly(false) } : undefined}
              />
            ) : (
              <TableViewport>
                <TableFrame>
                  <Table density="compact">
                    <TableHeader>
                      <TableRow>
                        <TableHead>Device</TableHead>
                        <TableHead>Tailscale IP</TableHead>
                        <TableHead>OS</TableHead>
                        <TableHead>State</TableHead>
                        <TableHead>Path</TableHead>
                        <TableHead>Traffic</TableHead>
                        <TableHead className="ts-row-actions-head">
                          <span className="ts-visually-hidden">Actions</span>
                        </TableHead>
                      </TableRow>
                    </TableHeader>
                    <TableBody>
                      {visiblePeers.map((peer) => {
                        const ping = pings[peer.id]
                        return (
                          <TableRow key={peer.id} interactive>
                            <TableCell>
                              <div className="ts-peer-name">
                                <StatusDot tone={peer.online ? 'accent' : 'ink'} />
                                <span className="ts-strong">{peer.hostname}</span>
                                {peer.exit_node_option && <Chip tone="neutral">exit node</Chip>}
                                {peer.exit_node && <Chip tone="accent">in use</Chip>}
                                {peer.tags.map((tag) => (
                                  <Chip key={tag} tone="neutral">
                                    {tag}
                                  </Chip>
                                ))}
                              </div>
                              {peer.dns_name && <div className="ts-mono ts-sub">{peer.dns_name}</div>}
                            </TableCell>
                            <TableCell className="ts-mono">{peer.tailscale_ips[0] ?? '–'}</TableCell>
                            <TableCell>{peer.os ?? '–'}</TableCell>
                            <TableCell>{peer.online ? (peer.active ? 'Active' : 'Online') : 'Offline'}</TableCell>
                            <TableCell>
                              {ping === 'pending'
                                ? 'Pinging…'
                                : typeof ping === 'string'
                                  ? ping
                                  : ping
                                    ? `${ping.direct ? 'Direct' : 'Relay'} · ${ping.replies.map((r) => (r.latency_ms == null ? '?' : `${r.latency_ms.toFixed(0)}ms`)).join(' ')}`
                                    : peer.relay
                                      ? `Relay ${peer.relay}`
                                      : peer.active
                                        ? 'Direct'
                                        : '–'}
                            </TableCell>
                            <TableCell className="ts-mono">
                              ↓ {formatBytes(peer.rx_bytes)} ↑ {formatBytes(peer.tx_bytes)}
                            </TableCell>
                            <TableCell className="ts-row-actions">
                              <IconButton label={`Ping ${peer.hostname}`} variant="ghost" disabled={busy || !peer.online || ping === 'pending'} onClick={() => void pingPeer(peer)}>
                                <Activity size={16} className={ping === 'pending' ? uiClasses.spin : undefined} />
                              </IconButton>
                            </TableCell>
                          </TableRow>
                        )
                      })}
                    </TableBody>
                  </Table>
                </TableFrame>
              </TableViewport>
            )}
          </SectionCard>
        )
      case 'network':
        return (
          <>
            <div className="ts-columns">
              <SectionCard title="Exit node">
                <p className="ts-note">Route this device's internet traffic through another device on the tailnet.</p>
                {exitNodes === null ? (
                  <LoadingRows rows={2} />
                ) : (
                  <>
                    <Select aria-label="Exit node" value={exitChoice} options={exitOptions} onChange={setExitChoice} />
                    {suggestion && <p className="ts-note">{suggestion}</p>}
                    <div className="ts-actions">
                      <Button variant="primary" disabled={busy || !online || !exitOptions.some((option) => option.value === exitChoice) || exitChoice === (exitNodes.current ?? '')} onClick={() => void applyExitNode()}>
                        Apply
                      </Button>
                      <Button variant="pill" disabled={busy || !online} onClick={() => void suggestExitNode()}>
                        Suggest
                      </Button>
                    </div>
                  </>
                )}
              </SectionCard>

              <SectionCard
                title="DNS"
                actions={
                  <IconButton label="Reload DNS status" variant="ghost" onClick={reloadSection}>
                    <RefreshCw size={16} />
                  </IconButton>
                }
              >
                {dns ? (
                  <dl className="ts-facts">
                    <div>
                      <dt>MagicDNS</dt>
                      <dd>
                        {dns.magic_dns ? 'On' : 'Off'}
                        {dns.magic_dns_suffix ? <span className="ts-mono"> · {dns.magic_dns_suffix}</span> : null}
                      </dd>
                    </div>
                    <div>
                      <dt>Resolvers</dt>
                      <dd className="ts-mono">{dns.resolvers.join(' · ') || 'system'}</dd>
                    </div>
                    <div>
                      <dt>Search domains</dt>
                      <dd className="ts-mono">{dns.search_domains.join(' · ') || '–'}</dd>
                    </div>
                    <div>
                      <dt>Split DNS</dt>
                      <dd className="ts-mono">{dns.split_dns_routes.map((r) => `${r.domain} → ${r.resolvers.join(', ')}`).join(' · ') || '–'}</dd>
                    </div>
                    <div>
                      <dt>Certificate domains</dt>
                      <dd className="ts-mono">{dns.cert_domains.join(' · ') || '–'}</dd>
                    </div>
                  </dl>
                ) : (
                  <LoadingRows rows={5} />
                )}
              </SectionCard>
            </div>

            <SectionCard
              title="Network check"
              actions={
                <Button variant="pill" size="sm" disabled={busy} onClick={() => void runNetcheck()}>
                  {working ? 'Running…' : netcheck ? 'Run again' : 'Run'}
                </Button>
              }
            >
              {netcheck ? (
                <dl className="ts-facts ts-facts-grid">
                  <div>
                    <dt>UDP</dt>
                    <dd>{yesNo(netcheck.udp)}</dd>
                  </div>
                  <div>
                    <dt>IPv4 / IPv6</dt>
                    <dd>
                      {yesNo(netcheck.ipv4)} / {yesNo(netcheck.ipv6)}
                    </dd>
                  </div>
                  <div>
                    <dt>Hard NAT</dt>
                    <dd>{yesNo(netcheck.mapping_varies_by_dest_ip)}</dd>
                  </div>
                  <div>
                    <dt>Port mapping</dt>
                    <dd>
                      UPnP {yesNo(netcheck.upnp)} · PMP {yesNo(netcheck.pmp)} · PCP {yesNo(netcheck.pcp)}
                    </dd>
                  </div>
                  <div>
                    <dt>Public IP</dt>
                    <dd className="ts-mono">{netcheck.global_v4 ?? netcheck.global_v6 ?? '–'}</dd>
                  </div>
                  <div>
                    <dt>Preferred relay</dt>
                    <dd>{netcheck.preferred_derp != null ? `DERP ${netcheck.preferred_derp}` : '–'}</dd>
                  </div>
                  <div className="ts-facts-wide">
                    <dt>Relay latency</dt>
                    <dd className="ts-mono">
                      {netcheck.region_latency_ms
                        .slice(0, 6)
                        .map((r) => `${r.region}: ${r.latency_ms.toFixed(0)}ms`)
                        .join(' · ') || '–'}
                    </dd>
                  </div>
                  {netcheck.captive_portal ? (
                    <div className="ts-facts-wide">
                      <dt>Captive portal</dt>
                      <dd>detected</dd>
                    </div>
                  ) : null}
                </dl>
              ) : (
                <p className="ts-note">Checks UDP reachability, NAT type, port mapping, and relay latency. Takes a few seconds.</p>
              )}
            </SectionCard>
          </>
        )
      case 'settings':
        return (
          <SectionCard
            title="Preferences"
            actions={
              <IconButton label="Reload preferences" variant="ghost" onClick={reloadSection}>
                <RefreshCw size={16} />
              </IconButton>
            }
          >
            {prefs ? (
              <>
                {prefRow('Accept subnet routes', prefs.accept_routes, 'accept_routes')}
                {prefRow('Accept tailnet DNS', prefs.accept_dns, 'accept_dns')}
                {prefRow('Shields up (block incoming connections)', prefs.shields_up, 'shields_up')}
                {prefRow('Tailscale SSH server', prefs.ssh, 'ssh')}
                {prefRow('Offer this device as an exit node', prefs.advertise_exit_node, 'advertise_exit_node')}
                {prefRow('LAN access while using an exit node', prefs.exit_node_allow_lan_access, 'exit_node_allow_lan_access')}
                {prefRow('Automatic updates', prefs.auto_update_apply, 'auto_update')}
                {prefRow('Web client on port 5252', prefs.webclient, 'webclient')}
              </>
            ) : (
              <LoadingRows rows={6} />
            )}
            {prefs || hostname !== undefined || routes !== undefined ? (
              <>
                <div className="ts-fields">
                  <Field label="Hostname override" hint="Empty uses the OS name.">
                    <Input value={hostnameDraft} onChange={setHostnameDraft} aria-label="Hostname" />
                  </Field>
                  <Field label="Advertised subnet routes" hint="Comma-separated CIDRs.">
                    <Input value={routesDraft} onChange={setRoutesDraft} placeholder="10.0.0.0/8, 192.168.1.0/24" aria-label="Advertised routes" />
                  </Field>
                </div>
                <div className="ts-actions">
                  <Button
                    variant="primary"
                    disabled={busy}
                    onClick={() =>
                      void setPref(
                        {
                          hostname: hostnameDraft.trim(),
                          advertise_routes: routesDraft
                            .split(',')
                            .map((r) => r.trim())
                            .filter(Boolean),
                        },
                        'Hostname and routes saved.',
                      )
                    }
                  >
                    Save
                  </Button>
                </div>
              </>
            ) : null}
          </SectionCard>
        )
      case 'files':
        return (
          <>
            <div className="ts-columns">
              <SectionCard
                title={
                  <>
                    <Send size={16} />
                    Send a file (Taildrop)
                  </>
                }
                actions={
                  <IconButton label="Reload targets" variant="ghost" onClick={reloadSection}>
                    <RefreshCw size={16} />
                  </IconButton>
                }
              >
                <Field label="File on this machine">
                  <Input value={sendPath} onChange={setSendPath} placeholder="/Users/you/report.pdf" aria-label="File path" />
                </Field>
                <Field label="Send to">
                  <Select
                    aria-label="Target device"
                    value={sendTarget}
                    options={sendOptions}
                    onChange={setSendTarget}
                    placeholder={fileTargets === null ? 'Loading…' : fileTargets.length ? 'Choose a device' : 'No device accepts files'}
                  />
                </Field>
                <div className="ts-actions">
                  <Button variant="primary" disabled={busy || !sendOptions.some((option) => option.value === sendTarget) || !sendPath.trim().startsWith('/') || !sendTarget} onClick={() => void sendFile()}>
                    Send
                  </Button>
                </div>
              </SectionCard>

              <SectionCard title="Receive files">
                <p className="ts-note">Moves everything in this device's Taildrop inbox into a directory.</p>
                <Field label="Directory">
                  <Input value={receiveDir} onChange={setReceiveDir} placeholder="/Users/you/Downloads" aria-label="Receive directory" />
                </Field>
                <Field label="If a file already exists">
                  <Select aria-label="Conflict" value={conflict} options={conflictOptions} onChange={setConflict} />
                </Field>
                <div className="ts-actions">
                  <Button variant="primary" disabled={busy || !receiveDir.trim().startsWith('/')} onClick={() => void receiveFiles()}>
                    Receive
                  </Button>
                </div>
              </SectionCard>
            </div>

            <SectionCard title="HTTPS certificate">
              <p className="ts-note">Fetches a Let's Encrypt certificate and key for one of this device's MagicDNS names.</p>
              <div className="ts-fields">
                <Field label="Domain">
                  <Select aria-label="Domain" value={certDomain} options={certOptions} onChange={setCertDomain} placeholder={certOptions.length ? 'Choose a domain' : 'HTTPS is not enabled for this tailnet'} />
                </Field>
                <Field label="Write into directory">
                  <Input value={certDir} onChange={setCertDir} placeholder="/Users/you/certs" aria-label="Certificate directory" />
                </Field>
              </div>
              <div className="ts-actions">
                <Button variant="primary" disabled={busy || !certOptions.some((option) => option.value === certDomain) || !certDomain || !certDir.trim().startsWith('/')} onClick={() => void fetchCert()}>
                  Fetch certificate
                </Button>
              </div>
            </SectionCard>
          </>
        )
      case 'account':
        return (
          <div className="ts-columns">
            <SectionCard
              title="Accounts"
              actions={
                <IconButton label="Reload accounts" variant="ghost" onClick={() => void loadAccount()}>
                  <RefreshCw size={16} />
                </IconButton>
              }
            >
              {accounts === null ? (
                <LoadingRows rows={2} />
              ) : accounts.length === 0 ? (
                <EmptyState icon={User} title="No account signed in" description="Sign in to add this device to a tailnet." action={{ label: 'Sign in', onClick: () => void login() }} />
              ) : (
                accounts.map((account) => (
                  <div key={account.id} className="ts-pref">
                    <span className="ts-pref-label">
                      {account.account}
                      <span className="ts-mono ts-sub"> {account.tailnet}</span>
                    </span>
                    {account.selected ? (
                      <Chip tone="success">Active</Chip>
                    ) : (
                      <Button variant="pill" size="sm" disabled={busy || !accountsFresh} onClick={() => void switchAccount(account.id)}>
                        Switch
                      </Button>
                    )}
                  </div>
                ))
              )}
              <div className="ts-actions">
                <Button variant="pill" disabled={busy} onClick={() => void login()}>
                  Sign in to another account
                </Button>
                <Button variant="pill" disabled={busy || !accountsFresh || !online} onClick={() => void logout()}>
                  Log out
                </Button>
              </div>
            </SectionCard>

            <SectionCard title="Client">
              {version || lock ? (
                <dl className="ts-facts">
                  <div>
                    <dt>Version</dt>
                    <dd className="ts-mono">{version?.long ?? status?.version ?? '–'}</dd>
                  </div>
                  <div>
                    <dt>Latest release</dt>
                    <dd className="ts-mono">{version?.upstream ?? (version ? 'up to date' : '–')}</dd>
                  </div>
                  <div>
                    <dt>Tailnet lock</dt>
                    <dd>{lock ? (lock.enabled ? `Enabled${lock.node_signed === false ? ' · this node is not signed' : ''}` : 'Not enabled') : '–'}</dd>
                  </div>
                  {lock?.node_key && (
                    <div>
                      <dt>Lock key</dt>
                      <dd className="ts-mono">{lock.node_key}</dd>
                    </div>
                  )}
                </dl>
              ) : (
                <LoadingRows rows={3} />
              )}
              <div className="ts-actions">
                <Button variant="pill" disabled={busy} onClick={() => void updateClient(true)}>
                  Check for updates
                </Button>
                <Button variant="pill" disabled={busy} onClick={() => void updateClient(false)}>
                  Update now
                </Button>
                <Button variant="pill" disabled={busy} onClick={() => void bugreport()}>
                  Bug report
                </Button>
              </div>
            </SectionCard>
          </div>
        )
      default:
        return null
    }
  })()

  return (
    <PageShell className="ts-shell">
      <PageHeader
        icon={<Globe size={16} />}
        title="Tailscale"
        description={status?.dns_name ? <span className="ts-mono">{status.dns_name}</span> : 'Your tailnet from the ADE'}
        actions={
          <>
            <span className="ts-updated">
              {updating ? (error ? 'Update failed' : 'Updating…') : refreshing ? 'refreshing…' : updatedLabel}
            </span>
            <IconButton label="Refresh status" variant="ghost" disabled={refreshing} onClick={() => void refresh()}>
              <RefreshCw size={16} className={refreshing ? uiClasses.spin : undefined} />
            </IconButton>
          </>
        }
        onClose={onRequestClose}
      />
      <PageBody side={panelSide}>
        <PageSidebar
          label="sections"
          side={panelSide}
          collapsible
          resizable
          storageKey="tailscale:sections"
          defaultWidth={236}
          minWidth={180}
          maxWidth={340}
          narrowBelow={640}
          narrowMode="drawer"
        >
          <List className="ts-side-list" aria-label="Tailscale sections">
            {sections.map((item) => {
              const Icon = item.icon
              return (
                <ListItem
                  key={item.id}
                  selected={section === item.id}
                  aria-current={section === item.id ? 'page' : undefined}
                  leading={<Icon className={uiClasses.icon} />}
                  label={item.label}
                  description={item.description}
                  trailing={sectionMeta(item.id)}
                  onClick={() => setSection(item.id)}
                />
              )
            })}
          </List>
        </PageSidebar>
        <PageMain className="ts-main">
          {error && <StatusPanel variant="alert" headline="Tailscale request failed" detail={error} />}
          {notice && !error && <StatusPanel variant="success" headline="Done" detail={notice} />}
          {status?.error && !error && <StatusPanel variant="warn" headline="Tailscale is not available" detail={status.error} />}
          {status && status.installed && !status.error && !online && section !== 'overview' && (
            <StatusPanel variant="warn" headline="Tailscale is not connected" detail="Connect from the Overview section; most actions need the node online." />
          )}
          <div key={section} className="ts-section" data-unmount-when-left={working || loginUrl || authorizationRequired ? '' : undefined}>
            {content}
          </div>
        </PageMain>
      </PageBody>

      <ConfirmDialog
        open={confirming && canCreate}
        onOpenChange={setConfirming}
        title="Publish to the internet?"
        description="Anyone with the link can open this until the route is stopped. Funnel carries no Tailscale identity headers, so the service cannot tell who is connecting."
        confirmLabel="Publish publicly"
        onConfirm={() => {
          setConfirming(false)
          void createShare(true)
        }}
      />
    </PageShell>
  )
}
