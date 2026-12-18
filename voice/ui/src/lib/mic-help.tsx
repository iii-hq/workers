/**
 * What to do when the microphone cannot open, said where the person is
 * looking. The mic's error used to live in a hover tooltip, which a phone
 * never shows: a blocked microphone looked like a dead button. Two cases
 * have a way forward, so each gets the exact steps for this browser:
 *
 * - `denied`: the prompt was refused (or a saved site setting refuses it).
 *   Only the person can lift it, in the browser's site settings.
 * - `insecure`: the page is not a secure context (a LAN `http://` address),
 *   so the browser offers no microphone and never prompts. Only an https://
 *   (or localhost) address fixes it.
 */
import {
  ShadcnButton,
  ShadcnDialog,
  ShadcnDialogContent,
  ShadcnDialogDescription,
  ShadcnDialogFooter,
  ShadcnDialogHeader,
  ShadcnDialogTitle,
} from '@iii-dev/console-ui'

export type MicHelpKind = 'denied' | 'insecure'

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

export function MicHelpDialog({
  kind,
  onClose,
  onRetry,
}: {
  kind: MicHelpKind | null
  onClose: () => void
  /** Ask again: a tap here is a fresh gesture, so the browser can prompt. */
  onRetry: () => void
}) {
  const browser = browserKind()
  const steps = kind === 'denied' ? deniedSteps(browser) : []
  return (
    <ShadcnDialog open={kind !== null} onOpenChange={(open) => { if (!open) onClose() }}>
      <ShadcnDialogContent className="voice-mic-help">
        <ShadcnDialogHeader>
          <ShadcnDialogTitle>
            {kind === 'insecure' ? 'The microphone needs a secure page' : 'Allow the microphone'}
          </ShadcnDialogTitle>
          <ShadcnDialogDescription>
            {kind === 'insecure'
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
        </ShadcnDialogFooter>
      </ShadcnDialogContent>
    </ShadcnDialog>
  )
}
