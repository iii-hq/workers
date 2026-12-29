import {
  Button,
  type Host,
  Input,
  SegmentedControl,
  Select,
  StatusPanel,
  uiClasses,
} from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { Box, Globe, LoaderCircle, Monitor } from '@iii-workers/icons'
import { forwardRef, useEffect, useImperativeHandle, useState } from 'react'
import {
  type ComputerDisplay,
  listSandboxImages,
  type SandboxImage,
  type StartSessionInput,
} from '../lib/computer'
import { explainError } from '../lib/explain-error'

/**
 * The stage's start surface while no desktop is open: the three ways to get
 * one as a single choice, the one field that choice needs, and one button.
 * `native` drives this machine (with a display picker when the host reports
 * more than one), `sandbox` boots an image from iii-sandbox's catalog in a
 * microVM, `remote` connects to a desktop somebody else runs. The last choice
 * is remembered per browser.
 */

type Mode = 'native' | 'sandbox' | 'remote'

const MODES = [
  {
    value: 'native' as const,
    label: 'This machine',
    icon: <Monitor size={16} aria-hidden />,
  },
  {
    value: 'sandbox' as const,
    label: 'Sandbox',
    icon: <Box size={16} aria-hidden />,
  },
  {
    value: 'remote' as const,
    label: 'Remote',
    icon: <Globe size={16} aria-hidden />,
  },
]

const HELP: Record<Mode, string> = {
  native:
    'Drives the screen this worker runs on. Clicks and keys reach the real machine.',
  sandbox:
    'A fresh Linux desktop in a microVM. Stopping the session throws it away.',
  remote:
    "Connects to a desktop someone else runs, through its guest executor's WebSocket.",
}

const STORAGE_KEY = 'computer:launcher'

interface Remembered {
  mode: Mode
  image?: string
}

function recall(): Remembered {
  try {
    const saved = JSON.parse(
      localStorage.getItem(STORAGE_KEY) ?? 'null',
    ) as Partial<Remembered> | null
    if (saved && MODES.some((m) => m.value === saved.mode)) {
      return {
        mode: saved.mode as Mode,
        image: typeof saved.image === 'string' ? saved.image : undefined,
      }
    }
  } catch {
    // private window or blocked storage: start from the default
  }
  return { mode: 'native' }
}

function remember(value: Remembered) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(value))
  } catch {
    // not persisted; the choice still applies to this start
  }
}

// Indices belong to one enumeration. Only carry a unique match across reads.
type MonitorChoice = { display: ComputerDisplay; unique: boolean }

function sameDisplay(a: ComputerDisplay, b: ComputerDisplay) {
  return a.name === b.name && a.width === b.width && a.height === b.height && a.builtin === b.builtin
}

function uniqueDisplay(displays: ComputerDisplay[], selected: ComputerDisplay) {
  return displays.filter((d) => sameDisplay(d, selected)).length === 1
}

function stillListed(displays: ComputerDisplay[], { display, unique }: MonitorChoice) {
  const atIndex = displays.find((d) => d.index === display.index)
  if (atIndex === display) return true
  if (!unique || !atIndex || atIndex.primary !== display.primary) return false
  return sameDisplay(atIndex, display) && uniqueDisplay(displays, display)
}

interface LauncherProps {
  host: Host
  displays: ComputerDisplay[]
  displaysFresh: boolean
  displaysLoading: boolean
  onEdit: () => void
  starting: boolean
  onStart: (input: StartSessionInput) => void
  /** Why the last start failed; shown under the button, where the eye already is. */
  error?: string | null
  onDismissError?: () => void
}

/** `ghcr.io/trycua/linux:24.04-slim` → `trycua/linux:24.04-slim`: the registry is noise here. */
export function shortRef(ref: string): string {
  const parts = ref.split('/')
  return parts.length > 2 && /[.:]/.test(parts[0]) ? parts.slice(1).join('/') : ref
}

/**
 * The sandbox images as cards, each with a tick box (one ticked at a time)
 * over a hidden radio, so the arrow keys move the choice as in any radio
 * group. With two or three images a dropdown only hides the choice.
 */
function ImageChoices({
  images,
  value,
  onChange,
}: {
  images: readonly SandboxImage[]
  value: string | undefined
  onChange: (name: string) => void
}) {
  return (
    <fieldset className="cp-ui-images">
      <legend className="cp-ui-images-label">Image</legend>
      <div className="cp-ui-images-list">
        {images.map((entry) => {
          const checked = entry.name === value
          return (
            <label
              key={entry.name}
              className="cp-ui-image"
              data-checked={checked || undefined}
            >
              <input
                type="radio"
                name="cp-ui-image"
                value={entry.name}
                checked={checked}
                onChange={() => onChange(entry.name)}
                className="cp-ui-image-input"
              />
              <span className="cp-ui-image-tick" aria-hidden />
              <span className="cp-ui-image-text">
                <span className="cp-ui-image-name">
                  {entry.name}
                  {entry.name === 'desktop' ? (
                    <span className="cp-ui-image-tag">Default</span>
                  ) : null}
                </span>
                {entry.ociRef ? (
                  <span className="cp-ui-image-ref" title={entry.ociRef}>
                    {shortRef(entry.ociRef)}
                  </span>
                ) : null}
              </span>
            </label>
          )
        })}
      </div>
    </fieldset>
  )
}

/** The same cards, empty, while iii-sandbox answers: the list holds its size. */
function ImageChoicesLoading() {
  return (
    <fieldset className="cp-ui-images" aria-busy>
      <legend className="cp-ui-images-label">Image</legend>
      <div className="cp-ui-images-list">
        {[0, 1].map((i) => (
          <span key={i} className="cp-ui-image is-loading" aria-hidden>
            <span className="cp-ui-image-tick" />
            <span className="cp-ui-image-text">
              <span className="cp-ui-image-bar" />
              <span className="cp-ui-image-bar short" />
            </span>
          </span>
        ))}
      </div>
      <span className="cp-ui-sr">Looking for desktop images</span>
    </fieldset>
  )
}

/** A page-level command submits whatever the launcher currently has set. */
export interface LauncherHandle {
  submit(): void
}

export const Launcher = forwardRef<LauncherHandle, LauncherProps>(
  function Launcher(
    { host, displays, displaysFresh, displaysLoading, onEdit, starting, onStart, error, onDismissError },
    ref,
  ) {
    const [initial] = useState(recall)
    const [mode, setMode] = useState<Mode>(initial.mode)
    const [chosenImage, setImage] = useState(initial.image)
    const [endpoint, setEndpoint] = useState('')
    // undefined follows the cursor, null asks the person to pick again.
    const [monitor, setMonitor] = useState<MonitorChoice | null>()
    // null while loading; read each time Sandbox is picked, so an iii-sandbox
    // added meanwhile shows up without a reload.
    const [images, setImages] = useState<SandboxImage[] | null>(null)
    const [imagesError, setImagesError] = useState<string | null>(null)

    useEffect(() => {
      if (mode !== 'sandbox') return
      let cancelled = false
      setImages(null)
      setImagesError(null)
      listSandboxImages(host.iii).then(
        (found) => {
          if (cancelled) return
          setImages(found)
        },
        (error: unknown) => {
          if (cancelled) return
          setImages([])
          setImagesError(errorMessage(error))
        },
      )
      return () => {
        cancelled = true
      }
    }, [host, mode])

    if (monitor && displaysFresh && !stillListed(displays, monitor)) setMonitor(null)
    const image = chosenImage ?? images?.find((entry) => entry.name === 'desktop')?.name ?? images?.[0]?.name
    const imageListed = images?.some((entry) => entry.name === image) === true
    const ready =
      !starting &&
      ((mode === 'native' && (monitor === undefined || (displaysFresh && monitor !== null))) ||
        (mode === 'sandbox' && imageListed) ||
        (mode === 'remote' && endpoint.trim() !== ''))

    const submit = () => {
      if (!ready) return
      remember({ mode, image: mode === 'sandbox' ? image : chosenImage })
      if (mode === 'sandbox' && image) onStart({ image })
      else if (mode === 'remote') onStart({ endpoint: endpoint.trim() })
      else
        onStart(
          monitor != null
            ? { native: true, monitor: monitor.display.index }
            : { native: true },
        )
    }

    useImperativeHandle(ref, () => ({ submit }))

    let field = null
    if (mode === 'native' && (displays.length > 1 || monitor !== undefined)) {
      field = (
        <Select
          value={monitor ? String(monitor.display.index) : undefined}
          options={displays.map((d) => ({
            value: String(d.index),
            label: `${d.name || `Display ${d.index}`}${d.primary ? ' (primary)' : ''}`,
            description: `${d.width}x${d.height}`,
          }))}
          onChange={(next) => {
            const display = displays.find((d) => String(d.index) === next)
            if (!display) return
            onEdit()
            setMonitor({ display, unique: uniqueDisplay(displays, display) })
          }}
          allowEmpty
          emptyLabel="Display under the cursor"
          onClear={() => setMonitor(undefined)}
          placeholder={monitor === null ? 'Choose a display' : 'Display under the cursor'}
          aria-label="Display"
          className="cp-ui-launch-field"
        />
      )
    } else if (mode === 'sandbox') {
      field =
        images !== null && images.length === 0 ? (
          <StatusPanel
            variant="warn"
            className="cp-ui-launch-panel"
            headline={
              imagesError ? 'Sandboxes need iii-sandbox' : 'No desktop images'
            }
            detail={
              imagesError
                ? "No sandbox adapter is serving sandbox::*. Run `iii call compose::add worker=iii-sandbox`, then add a desktop image to sandbox-libkrun's custom_images; the computer worker's README has the snippet."
                : "iii-sandbox lists no desktop image. Add one to sandbox-libkrun's custom_images, such as ghcr.io/trycua/linux:24.04-slim-20261013-36bc520."
            }
          />
        ) : images === null ? (
          <ImageChoicesLoading />
        ) : (
          <ImageChoices
            images={images}
            value={image}
            onChange={(next) => {
              onEdit()
              setImage(next)
            }}
          />
        )
    } else if (mode === 'remote') {
      field = (
        <Input
          value={endpoint}
          onChange={(next) => {
            onEdit()
            setEndpoint(next)
          }}
          placeholder="ws://host:8000"
          preserveCase
          aria-label="Guest executor endpoint"
          className="cp-ui-launch-field"
        />
      )
    }

    return (
      <div className="cp-ui-launch" data-unmount-when-left={endpoint || starting ? '' : undefined}>
        <Monitor size={28} aria-hidden className="cp-ui-launch-icon" />
        <h2 className="cp-ui-launch-title">Start a desktop</h2>
        <p className="cp-ui-launch-body">
          Desktops you or agents start appear in the session list, live.
        </p>
        <form
          className="cp-ui-launch-form"
          onSubmit={(event) => {
            event.preventDefault()
            submit()
          }}
        >
          <SegmentedControl<Mode>
            value={mode}
            onChange={(next) => {
              onEdit()
              setMode(next)
            }}
            options={MODES}
            variant="radio"
            aria-label="What to drive"
            className="cp-ui-launch-modes"
          />
          <p className="cp-ui-launch-help">{HELP[mode]}</p>
          {field}
          {mode === 'native' && !displaysFresh && (displays.length > 1 || monitor !== undefined) ? (
            <small>{displaysLoading ? 'Updating displays…' : 'Could not update displays'}</small>
          ) : null}
          {mode === 'native' && displaysFresh && monitor === null ? (
            <small>The display list changed. Choose a display again or use the one under the cursor.</small>
          ) : null}
          {mode === 'sandbox' && images?.length && chosenImage && !imageListed ? (
            <small>{chosenImage} is no longer listed. Choose another image.</small>
          ) : null}
          <Button
            type="submit"
            variant="primary"
            disabled={!ready}
            className="cp-ui-launch-go"
          >
            {starting ? (
              <LoaderCircle size={16} aria-hidden className={uiClasses.spin} />
            ) : null}
            {starting ? 'Starting' : 'Start desktop'}
          </Button>
          {error && !starting ? <StartError message={error} onDismiss={onDismissError} /> : null}
          {starting && mode === 'sandbox' ? (
            <p role="status" className="cp-ui-launch-note">
              Booting the microVM. The first boot of an image downloads it,
              which can take a minute or two.
            </p>
          ) : null}
        </form>
      </div>
    )
  },
)

/** A failed start, said plainly under the button, with the settings pane to open when there is one. */
function StartError({
  message,
  onDismiss,
}: {
  message: string
  onDismiss?: () => void
}) {
  const explained = explainError(message)
  return (
    <StatusPanel
      variant="alert"
      role="alert"
      className="cp-ui-launch-error"
      headline={explained.headline}
      detail={
        explained.detail || explained.settingsUrl ? (
          <>
            {explained.detail}
            {explained.settingsUrl ? (
              <a className="cp-ui-launch-error-link" href={explained.settingsUrl}>
                {explained.settingsLabel}
              </a>
            ) : null}
          </>
        ) : undefined
      }
      action={
        onDismiss ? (
          <Button variant="ghost" size="sm" onClick={onDismiss}>
            Dismiss
          </Button>
        ) : undefined
      }
    />
  )
}
