/**
 * "Copy sign-ins from another browser…": pick a profile agents can't use, give
 * the code to the program on the other computer, compare four words, load. Closing it
 * before the end cancels, and the worker wipes what it has.
 */

import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  type ExtensionIii,
  Select,
  StatusPanel,
} from '@iii-dev/console-ui'
import { copyText } from '@iii-dev/console-ui/format'
import { useEffect, useMemo, useRef, useState } from 'react'
import { errorMessage } from '../lib/browser'
import { type BrowserProfile, newProfileName } from '../lib/profiles'
import {
  type ArrivedSite,
  clock,
  countOf,
  endedSentence,
  type LoadedSignIns,
  leftBehind,
  loadedSentences,
  replaced,
  type SignInOffer,
  type SignInsStatus,
  signInsStatus,
} from '../lib/sign-ins'
import { signInsCopying } from '../lib/sign-ins-copying'

/** The choice that isn't a profile yet. */
const NEW = 'new'
const ASK_EVERY_MS = 1_500

interface CopySignInsDialogProps {
  iii: ExtensionIii
  profiles: readonly BrowserProfile[]
  /** Where this page is open: the program sends to nowhere else. */
  address: string
  /** A profile was made, or is gone again. */
  onProfiles: () => void
  onClose: () => void
}

export function CopySignInsDialog({
  iii,
  profiles,
  address,
  onProfiles,
  onClose,
}: CopySignInsDialogProps) {
  const closed = profiles.filter((profile) => !profile.agents)
  const [into, setInto] = useState(closed[0]?.id ?? NEW)
  const [offer, setOffer] = useState<SignInOffer | null>(null)
  const [status, setStatus] = useState<SignInsStatus | null>(null)
  const [done, setDone] = useState<LoadedSignIns | null>(null)
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  /** Why the worker can't be asked how far it is. */
  const [unheard, setUnheard] = useState<string | null>(null)

  const copying = useMemo(() => signInsCopying(iii), [iii])
  // The present one, without closing when only this changed.
  const profilesChanged = useRef(onProfiles)
  useEffect(() => {
    profilesChanged.current = onProfiles
  }, [onProfiles])
  useEffect(() => {
    copying.open()
    return () => copying.close(() => profilesChanged.current())
  }, [copying])

  const start = async () => {
    setBusy(true)
    setProblem(null)
    setUnheard(null)
    setStatus(null)
    setOffer(null)
    try {
      const made = await copying.start(
        into === NEW ? { newProfile: newProfileName(profiles) } : { profile: into },
        address,
      )
      if (made && into === NEW) {
        setInto(made.profile)
        onProfiles()
      }
      setOffer(made)
    } catch (error) {
      setProblem(errorMessage(error))
    }
    setBusy(false)
  }

  const ticket = offer?.ticket
  const finished = status?.step === 'over' || done !== null
  useEffect(() => {
    if (!ticket || finished || busy) return
    let stopped = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const ask = async () => {
      try {
        const next = await signInsStatus(iii, ticket)
        if (stopped) return
        setStatus(next)
        setUnheard(null)
      } catch (error) {
        if (stopped) return
        setUnheard(errorMessage(error))
      }
      timer = setTimeout(() => void ask(), ASK_EVERY_MS)
    }
    void ask()
    return () => {
      stopped = true
      clearTimeout(timer)
    }
  }, [iii, ticket, finished, busy])

  const load = async () => {
    setBusy(true)
    setProblem(null)
    try {
      setDone(await copying.load())
    } catch (error) {
      setProblem(errorMessage(error))
    }
    setBusy(false)
  }

  const loading = busy && status?.step === 'arrived'
  return (
    <Dialog open onOpenChange={(next) => (next || loading ? undefined : onClose())}>
      <DialogContent className="br-ui-sign-ins">
        <DialogTitle>Copy sign-ins from another browser</DialogTitle>
        <DialogDescription>
          Sign-ins you pick on another computer are copied into a profile of this browser that agents
          can't use.
        </DialogDescription>
        <div className="br-ui-sign-ins-body">
          {done ? (
            <Done done={done} />
          ) : status?.step === 'over' && status.ended ? (
            <StatusPanel variant="warn" role="status" headline={endedSentence(status.ended)} />
          ) : status?.step === 'arrived' ? (
            <Arrived status={status} />
          ) : offer ? (
            <Waiting code={offer.secret_code} address={address} seconds={status?.seconds ?? offer.seconds} />
          ) : (
            <Where closed={closed} into={into} disabled={busy} onInto={setInto} />
          )}
          {(problem ?? unheard) ? (
            <StatusPanel variant="alert" role="alert" headline={problem ?? unheard} />
          ) : null}
          <div className="br-ui-sign-ins-actions">
            <Button variant="secondary" size="md" disabled={loading} onClick={onClose}>
              {finished ? 'Close' : 'Cancel'}
            </Button>
            {done ? null : status?.step === 'arrived' ? (
              <Button variant="primary" size="md" disabled={busy} onClick={() => void load()}>
                {loading ? 'Loading…' : 'Load'}
              </Button>
            ) : !offer || finished ? (
              <Button variant="primary" size="md" disabled={busy} onClick={() => void start()}>
                {offer ? 'Make a new code' : 'Make a code'}
              </Button>
            ) : null}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  )
}

interface WhereProps {
  closed: readonly BrowserProfile[]
  into: string
  disabled: boolean
  onInto: (profile: string) => void
}

export function Where({ closed, into, disabled, onInto }: WhereProps) {
  return (
    <>
      <div className="br-ui-sign-ins-field">
        <label htmlFor="br-ui-sign-ins-into">Copy into</label>
        <Select
          id="br-ui-sign-ins-into"
          value={into}
          disabled={disabled}
          onChange={onInto}
          options={[
            ...closed.map((profile) => ({ value: profile.id, label: profile.name })),
            { value: NEW, label: 'A new profile' },
          ]}
        />
      </div>
      <p className="br-ui-sign-ins-note">
        Only profiles that agents can't use are listed. If you open one to agents later, they are
        signed in there too.
      </p>
    </>
  )
}

interface WaitingProps {
  code: string
  address: string
  seconds: number
}

export function Waiting({ code, address, seconds }: WaitingProps) {
  const [copied, setCopied] = useState<boolean | null>(null)
  return (
    <>
      <ol className="br-ui-sign-ins-steps">
        <li>
          On the computer with the other browser, run <code>copy-sign-ins</code>.
        </li>
        <li>
          Type this address there: <code>{address}</code>
        </li>
        <li>Paste this code when it asks for it.</li>
      </ol>
      <div className="br-ui-sign-ins-code">
        {/* All of it is there, to select; what doesn't fit is cut off. */}
        <code role="img" aria-label="The code for the program">
          {code}
        </code>
        <Button
          variant="secondary"
          size="sm"
          onClick={() => void copyText(code).then(setCopied, () => setCopied(false))}
        >
          {copied ? 'Copied' : 'Copy code'}
        </Button>
      </div>
      {copied === false ? (
        <p className="br-ui-sign-ins-note" role="alert">
          The code couldn't be copied. Select it instead.
        </p>
      ) : null}
      <StatusPanel
        variant="warn"
        headline="Only use this code if you opened this page yourself."
        detail="Whoever has you paste a code of theirs gets your sign-ins."
      />
      <p className="br-ui-sign-ins-note br-ui-num">
        Waiting for the program. The code works once, for {clock(seconds)} more.
      </p>
    </>
  )
}

export function Arrived({ status }: { status: SignInsStatus }) {
  return (
    <>
      <div className="br-ui-sign-ins-words">
        <span>The program must show the same four words. If it doesn't, cancel.</span>
        <strong>{status.words}</strong>
      </div>
      <ul className="br-ui-sign-ins-sites" aria-label="Sites that arrived">
        {status.sites.map((site) => (
          <SiteRow key={site.site} site={site} />
        ))}
      </ul>
      <p className="br-ui-sign-ins-note br-ui-num">
        {status.replaces_known === undefined
          ? 'Looking at what the profile already has… '
          : status.replaces_known
            ? null
            : "The profile couldn't be looked at. What it has for these sites is replaced. "}
        Load them within {clock(status.seconds)}, or they are wiped.
      </p>
    </>
  )
}

function SiteRow({ site }: { site: ArrivedSite }) {
  const notes = [replaced(site), leftBehind(site)].filter((note) => note !== null)
  return (
    <li>
      <span className="br-ui-sign-ins-site">
        <span className="br-ui-mono">{site.site}</span>
        {notes.map((note) => (
          <span key={note} className="br-ui-sign-ins-note">
            {note}
          </span>
        ))}
      </span>
      <span className="br-ui-sign-ins-note br-ui-num">{countOf(site)}</span>
    </li>
  )
}

function Done({ done }: { done: LoadedSignIns }) {
  return <StatusPanel role="status" {...loadedSentences(done)} />
}
