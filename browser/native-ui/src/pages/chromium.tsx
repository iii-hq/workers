/**
 * Chromium missing on the engine's host (design §8.4): the root checks
 * `chromium::status` once, and without one shows the install, its progress
 * (observed on `browser::on-chromium-install-progress` only while
 * installing and visible)
 * and its failure with the worker's hint.
 */

import {
  Button,
  Column,
  createEffect,
  createSignal,
  EmptyState,
  iii,
  onCleanup,
  onMount,
  Progress,
  Show,
  StatusPanel,
  Text,
} from '@iii-dev/native-ui'
import { browser, type ChromiumStatus, EVENT, type InstallProgress, listen } from '../api'
import { megabytes, readable } from '../format'

/** `unknown` until the status answers; the tab list shows meanwhile (the usual case is a Chromium). */
export type ChromiumState = 'unknown' | 'ok' | 'missing' | 'installing' | 'failed'

export interface Chromium {
  state: () => ChromiumState
  progress: () => InstallProgress | null
  status: () => ChromiumStatus | null
  install: () => void
}

const RUNNING = new Set(['resolving', 'downloading', 'extracting', 'verifying'])

/** The Chromium check of the root page; `onReady` runs when an install finishes. */
export function useChromium(onReady: () => void): Chromium {
  const [state, setState] = createSignal<ChromiumState>('unknown')
  const [progress, setProgress] = createSignal<InstallProgress | null>(null)
  const [status, setStatus] = createSignal<ChromiumStatus | null>(null)
  /** Install pressed: the call goes out once the progress observer is ready. */
  let wanted = false

  const apply = (s: ChromiumStatus | null) => {
    if (!s) return
    setStatus(s)
    if (s.found || (s.engine && s.engine !== 'chromium')) return finish(false)
    const job = s.job
    if (job && RUNNING.has(job.phase)) {
      setProgress(job)
      setState('installing')
    } else if (job?.phase === 'failed' && state() !== 'missing') {
      setProgress(job)
      setState('failed')
    } else if (state() !== 'installing') setState('missing')
  }

  const finish = (installed: boolean) => {
    setState('ok')
    setProgress(null)
    if (installed) onReady()
  }

  const fail = (p: InstallProgress) => {
    setProgress(p)
    setState('failed')
  }

  const onProgress = (p: InstallProgress) => {
    if (state() !== 'installing') return
    if (p.phase === 'done') finish(true)
    else if (p.phase === 'failed') fail(p)
    else setProgress(p)
  }

  onMount(() => {
    // A worker without the function (an older one) is treated as having a Chromium.
    browser.chromiumStatus().then(apply, () => {
      if (state() === 'unknown') setState('ok')
    })
  })

  createEffect(() => {
    if (state() !== 'installing' || !iii.env.visible) return
    const off = listen<InstallProgress>(EVENT.installProgress, {}, onProgress)
    let alive = true
    onCleanup(() => {
      alive = false
      off()
    })
    void off.ready.then(async () => {
      if (!alive) return
      if (!wanted) {
        // Visible again mid-install: catch up on what the events said meanwhile.
        browser.chromiumStatus().then(
          (s) => {
            if (state() === 'installing') apply(s)
          },
          () => {},
        )
        return
      }
      wanted = false
      try {
        const result = await browser.chromiumInstall()
        if (result?.status === 'already-installed') finish(true)
      } catch (err) {
        fail({ job_id: '', phase: 'failed', bytes_done: 0, error: readable(err) })
      }
    })
  })

  return {
    state,
    progress,
    status,
    install: () => {
      wanted = true
      setProgress({ job_id: '', phase: 'resolving', bytes_done: 0 })
      setState('installing')
    },
  }
}

/** What an install step says, and how far it is (null = indeterminate). */
export function describe(p: InstallProgress): { text: string; value: number | null } {
  const fraction = p.bytes_total ? Math.min(1, p.bytes_done / p.bytes_total) : null
  switch (p.phase) {
    case 'downloading':
      return { text: megabytes(p.bytes_done, p.bytes_total), value: fraction }
    case 'extracting':
      return { text: `Unpacking · ${megabytes(p.bytes_done, p.bytes_total)}`, value: fraction }
    case 'verifying':
      return { text: 'Checking that it starts…', value: null }
    default:
      return { text: 'Looking for the newest one…', value: null }
  }
}

/** The root's body while Chromium is missing, installing or failed. */
export function ChromiumSetup(props: { chromium: Chromium }) {
  const c = props.chromium
  const online = () => iii.env.online
  const support = () => c.status()?.install
  const size = () => {
    const mb = support()?.approx_download_mb
    return typeof mb === 'number' && mb > 0 ? ` of about ${Math.round(mb)} MB` : ''
  }
  const failure = () => {
    const p = c.progress()
    return [p?.error, p?.hint].filter(Boolean).join('\n\n') || 'The install stopped.'
  }
  return (
    <Column testTag="chromium" weight={1} gap={16} padding={[24, 16]}>
      <Show when={c.state() === 'installing'}>
        <Column testTag="chromium-installing" gap={12}>
          <Text role="heading">Getting it ready</Text>
          <Progress testTag="chromium-progress" value={describe(c.progress() ?? emptyJob).value} tone="accent" />
          <Text testTag="chromium-phase" role="small" tone="muted">
            {describe(c.progress() ?? emptyJob).text}
          </Text>
        </Column>
      </Show>
      <Show when={c.state() === 'failed'}>
        <StatusPanel
          testTag="chromium-failed"
          variant="alert"
          headline="The browser isn't ready"
          detail={failure()}
          action={
            <Button testTag="chromium-retry" small enabled={online()} onPress={c.install}>
              Retry
            </Button>
          }
        />
      </Show>
      <Show when={c.state() === 'missing'}>
        <EmptyState
          testTag="chromium-missing"
          icon="globe"
          title={support()?.supported === false ? "The browser can't run here" : 'Open a page here'}
          description={
            support()?.supported === false
              ? `It needs a Chromium on the engine's machine. ${support()?.reason ?? ''}`.trim()
              : `The browser needs a one-time download${size()}`
          }
          actions={
            <Show when={support()?.supported !== false}>
              <Button testTag="chromium-install" kind="primary" icon="download" enabled={online()} onPress={c.install}>
                Get it ready
              </Button>
            </Show>
          }
        />
      </Show>
    </Column>
  )
}

const emptyJob: InstallProgress = { job_id: '', phase: 'resolving', bytes_done: 0 }
