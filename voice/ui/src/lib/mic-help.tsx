/**
 * What to do when the microphone cannot open, said where the person is
 * looking. The mic's error used to live in a hover tooltip, which a phone
 * never shows: a blocked microphone looked like a dead button. Three cases
 * have a way forward, so each gets its steps:
 *
 * - `denied`: the prompt was refused (or a saved site setting refuses it).
 *   Only the person can lift it, in the browser's site settings.
 * - `insecure`: the page is not a secure context (a LAN `http://` address),
 *   so the browser offers no microphone and never prompts. Only an https://
 *   (or localhost) address fixes it.
 * - `setup`: Voice cannot listen as it is set now, a model nobody downloaded
 *   for one. The worker says what is missing; its page is where it is set.
 *
 * `MicHelp` is drawn once for the whole console, above whatever is on
 * screen, so a dictation a key started in a code editor explains itself too.
 */
import {
  type Host,
  ShadcnButton,
  ShadcnDialog,
  ShadcnDialogContent,
  ShadcnDialogDescription,
  ShadcnDialogFooter,
  ShadcnDialogHeader,
  ShadcnDialogTitle,
} from '@iii-dev/console-ui'
import { RotateCcw, X } from '@iii-workers/icons'
import { useEffect, useSyncExternalStore } from 'react'
import { micUnavailableReason } from './capture'
import type { DictationController, MicHelpKind } from './dictation'

export type Browser = 'ios' | 'safari' | 'other'

export function browserKind(): Browser {
  if (typeof navigator === 'undefined') return 'other'
  const ua = navigator.userAgent
  // iPadOS reports a Mac; a touch screen gives it away.
  const ios = /iP(hone|ad|od)/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1)
  if (ios) return 'ios'
  if (/Safari\//.test(ua) && !/Chrome|Chromium|Edg|OPR/.test(ua)) return 'safari'
  return 'other'
}

function deniedSteps(browser: Browser): React.ReactNode[] {
  if (browser === 'ios') {
    return [
      <>Tap the <b>page menu</b> button on the left of the address bar.</>,
      <>Tap <b>Website Settings</b>.</>,
      <>Set <b>Microphone</b> to <b>Allow</b>.</>,
    ]
  }
  if (browser === 'safari') {
    return [
      <>In the menu bar, choose <b>Safari</b> → <b>Settings for This Website</b>.</>,
      <>Set <b>Microphone</b> to <b>Allow</b>.</>,
    ]
  }
  return [
    <>Click the icon on the left of the address bar.</>,
    <>Set <b>Microphone</b> to <b>Allow</b>.</>,
  ]
}

/**
 * Safari on iOS asks for the microphone again on each visit until the site
 * is set to Allow: nothing this page does can keep the answer. Say where
 * that setting is (only in Safari, whose menus these steps name).
 */
export function IosMicPromptHint({ className }: { className?: string }) {
  // Chrome, Firefox, Edge and Opera on iOS keep site permissions elsewhere.
  if (browserKind() !== 'ios' || /CriOS|FxiOS|EdgiOS|OPiOS/.test(navigator.userAgent)) return null
  return (
    <p className={className}>
      Safari asks for the microphone on every visit. To stop it, tap the <b>page menu</b> on the left of the
      address bar, then <b>Website Settings</b>, and set <b>Microphone</b> to <b>Allow</b>.
    </p>
  )
}

const TITLES: Record<MicHelpKind, string> = {
  denied: 'Allow the microphone',
  insecure: 'The microphone needs a secure page',
  setup: 'Voice is not ready to listen',
}

/** Start, unless this page can never reach the microphone: then explain. */
export function startOrExplain(controller: DictationController): void {
  if (micUnavailableReason()) controller.explain('insecure')
  else void controller.start()
}

export function MicHelp({ host, controller }: { host: Host; controller: DictationController }) {
  const { help, error } = useSyncExternalStore(controller.subscribe, controller.getState)
  return (
    <MicHelpDialog
      kind={help ?? null}
      says={error}
      onClose={controller.dismissHelp}
      onRetry={() => {
        controller.dismissHelp()
        startOrExplain(controller)
      }}
      onSetup={() => {
        controller.dismissHelp()
        host.panels?.open({ pageId: 'voice', context: { action: 'setup' } })
      }}
    />
  )
}

const NOTICE_MS = 12_000

/**
 * What a dictation came to when no text says it: nothing was understood, or a
 * service did not write. What was said is still here then, and stays until the
 * person decides.
 */
export function DictationNotice({ controller, onText, onInsert }: {
  controller: DictationController
  onText: (text: string) => void
  /** Puts what was heard where that dictation was meant to go, and takes it off the list. */
  onInsert?: () => void
}) {
  const { outcome, unwritten, status } = useSyncExternalStore(controller.subscribe, controller.getState)
  useEffect(() => {
    if (!outcome) return
    const timer = window.setTimeout(controller.dismissOutcome, NOTICE_MS)
    return () => window.clearTimeout(timer)
  }, [outcome, controller])
  if (unwritten) {
    const deliver = (text: string) => { if (text.trim()) onText(text.trim()) }
    return (
      <div className="voice-said-bar voice-notice-bar" role="alert">
        <span className="voice-said-notice">Your dictation could not be written: {unwritten.why}{unwritten.others ? ` ${unwritten.others} more ${unwritten.others === 1 ? 'is' : 'are'} kept behind it.` : ''}</span>
        <button type="button" className="voice-turn-action" disabled={status !== 'error' && status !== 'idle'} onClick={() => void controller.writeAgain().then(deliver)}>
          <RotateCcw size={16} /> Try again
        </button>
        {unwritten.heard ? (
          <button type="button" className="voice-turn-action" title={unwritten.heard}
            onClick={onInsert ?? (() => { controller.dismissUnwritten(); deliver(unwritten.heard) })}>
            Insert what was heard
          </button>
        ) : null}
        <button type="button" className="voice-turn-action" aria-label="Throw the dictation away" onClick={controller.dismissUnwritten}><X size={16} /></button>
      </div>
    )
  }
  if (!outcome) return null
  return (
    <div className="voice-said-bar voice-notice-bar" role="status">
      <span className="voice-said-notice">{outcome}</span>
      <button type="button" className="voice-turn-action" aria-label="Close" onClick={controller.dismissOutcome}><X size={16} /></button>
    </div>
  )
}

export function MicHelpDialog({
  kind,
  says,
  onClose,
  onRetry,
  onSetup,
}: {
  kind: MicHelpKind | null
  /** The worker's own words, for `setup`. */
  says?: string
  onClose: () => void
  /** Ask again: a tap here is a fresh gesture, so the browser can prompt. */
  onRetry: () => void
  onSetup: () => void
}) {
  const browser = browserKind()
  const steps = kind === 'denied' ? deniedSteps(browser) : []
  return (
    <ShadcnDialog open={kind !== null} onOpenChange={(open) => { if (!open) onClose() }}>
      <ShadcnDialogContent className="voice-mic-help">
        <ShadcnDialogHeader>
          <ShadcnDialogTitle>{kind ? TITLES[kind] : ''}</ShadcnDialogTitle>
          <ShadcnDialogDescription>
            {kind === 'setup' ? says : kind === 'insecure'
              ? 'Browsers only share the microphone with pages opened over HTTPS or on localhost. Open this page with its https:// address, then tap the mic again.'
              : `${browser === 'other' ? 'The browser' : 'Safari'} blocked the microphone for this page. To dictate:`}
          </ShadcnDialogDescription>
        </ShadcnDialogHeader>
        {steps.length > 0 ? (
          <ol className="voice-mic-help-steps">
            {steps.map((step, index) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: fixed, ordered steps
              <li key={index}>{step}</li>
            ))}
          </ol>
        ) : null}
        {kind === 'denied' && browser !== 'other' ? (
          <p className="voice-mic-help-note">Allow also stops Safari asking on every visit.</p>
        ) : null}
        <ShadcnDialogFooter>
          <ShadcnButton variant="outline" onClick={onClose}>
            Close
          </ShadcnButton>
          {kind === 'denied' ? (
            <ShadcnButton onClick={onRetry}>Try again</ShadcnButton>
          ) : null}
          {kind === 'setup' ? <ShadcnButton onClick={onSetup}>Open Voice's setup</ShadcnButton> : null}
        </ShadcnDialogFooter>
      </ShadcnDialogContent>
    </ShadcnDialog>
  )
}
