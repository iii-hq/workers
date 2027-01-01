import { Button, type Host, PageHeader, type PageRenderProps, PageShell, useTheme } from '@iii-dev/console-ui'
import { useEffect, useState } from 'react'
import { MIN_PROMPTS, type Response } from '../../src/report/types'
import { StartPage } from './StartPage'
import { WrappedStory } from './story/WrappedStory'

/** A year of thousands of chats takes a while the first time. */
const TIMEOUT_MS = 180_000

type State = { is: 'reading' } | { is: 'ready'; year: Response } | { is: 'failed'; why: string }

/** Some systems report a zone nobody knows, such as `Etc/Unknown`. Their days are counted in UTC, and the start page says so. */
function ownTimeZone(): string | undefined {
  const { timeZone } = Intl.DateTimeFormat().resolvedOptions()
  try {
    return Intl.DateTimeFormat('en-US', { timeZone }).resolvedOptions().timeZone
  } catch {
    return undefined
  }
}

/** A ref that focuses what it is given, for a button that comes back. */
const focusIt = (button: HTMLButtonElement | null) => button?.focus({ preventScroll: true })

export function WrappedPage({ host, visible, onRequestClose }: { host: Host } & Partial<PageRenderProps>) {
  return (
    <PageShell>
      <PageHeader title="Wrapped" onClose={onRequestClose} />
      <div className="wr-pane">
        <Year host={host} isVisible={visible !== false} />
      </div>
    </PageShell>
  )
}

function Year({ host, isVisible }: { host: Host; isVisible: boolean }) {
  const theme = useTheme()
  const [state, setState] = useState<State>({ is: 'reading' })
  const [attempt, setAttempt] = useState(0)
  const [timeZone] = useState(ownTimeZone)
  const [playing, setPlaying] = useState(false)
  const [hasPlayed, setHasPlayed] = useState(false)

  // `attempt` counts the person's "Try again".
  useEffect(() => {
    let isOpen = true
    host.iii.call<Response>('wrapped::report', { time_zone: timeZone }, { timeoutMs: TIMEOUT_MS }).then(
      (year) => isOpen && setState({ is: 'ready', year }),
      (cause) => isOpen && setState({ is: 'failed', why: cause instanceof Error ? cause.message : String(cause) }),
    )
    return () => {
      isOpen = false
    }
  }, [host, attempt, timeZone])

  if (playing && state.is === 'ready') {
    return (
      <WrappedStory
        report={state.year.report}
        titles={state.year.titles}
        appearance={theme}
        isVisible={isVisible}
        onClose={() => {
          setPlaying(false)
          setHasPlayed(true)
        }}
      />
    )
  }
  if (state.is === 'failed') {
    return (
      <StartPage
        title="Your year could not be read."
        actions={
          <>
            <p>{state.why}</p>
            <Button
              className="hz-button"
              onClick={() => {
                setState({ is: 'reading' })
                setAttempt((count) => count + 1)
              }}
            >
              Try again
            </Button>
          </>
        }
      />
    )
  }
  if (state.is === 'ready' && state.year.report.prompts < MIN_PROMPTS) {
    return (
      <StartPage
        title="Not enough prompts yet."
        actions={
          <p>
            {state.year.report.prompts} of the {MIN_PROMPTS} a look back at {state.year.report.year} needs.
          </p>
        }
      />
    )
  }
  const unread = state.is === 'ready' ? state.year.unread_chats : 0
  const warnings = [
    !timeZone && 'Your time zone could not be read, so days and hours are counted in UTC.',
    unread > 0 &&
      `${unread} ${unread === 1 ? 'chat' : 'chats'} could not be read and ${unread === 1 ? 'is' : 'are'} not counted.`,
  ].filter(Boolean)
  return (
    <StartPage
      title="Your year in iii."
      actions={
        <>
          <p>
            {warnings.length > 0
              ? warnings.join(' ')
              : 'Counted where your iii runs, from times, models and costs. Never from what was said.'}
          </p>
          <Button
            ref={hasPlayed ? focusIt : undefined}
            className="hz-button"
            disabled={state.is === 'reading'}
            onClick={() => setPlaying(true)}
          >
            {state.is === 'reading' ? 'Reading your year…' : 'Start'}
          </Button>
        </>
      }
    />
  )
}
