import { LoaderCircle, Mic } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { IconButton } from '@/components/ui/IconButton'
import { useWorkerPagesOff, WORKER_PAGES_OFF } from '@/lib/ui-slots'
import { cn } from '@/lib/utils'
import {
  dismissVoiceSetup,
  installVoice,
  useVoiceSetup,
} from '@/lib/voice-setup'
import { asSentence, FolderNotice } from './FolderNotice'

/**
 * The composer's mic while the voice worker's own is not there: a new
 * stack has no voice worker, so without this there would be no mic at all.
 * Clicking adds voice through compose and, once its mic loads, starts
 * dictating; the worker's mic then takes this one's place. Where worker pages
 * are off that mic never comes, so this one adds nothing and says why.
 */
export function VoiceSetupMic() {
  const setup = useVoiceSetup()
  const pagesOff = useWorkerPagesOff()
  const installing = setup.phase === 'installing'
  const tooltip = pagesOff
    ? `${WORKER_PAGES_OFF.title}. ${WORKER_PAGES_OFF.description}`
    : setup.phase === 'installing'
      ? (setup.note ?? 'Setting up voice')
      : 'Dictate'
  return (
    <IconButton
      label={installing ? 'Setting up voice' : 'Dictate'}
      tooltip={tooltip}
      tooltipSide="top"
      className="pointer-coarse:size-control-touch"
      data-voice-setup={setup.phase}
      aria-busy={installing || undefined}
      aria-disabled={pagesOff || undefined}
      onClick={() => {
        if (!pagesOff) void installVoice()
      }}
    >
      {installing ? (
        <LoaderCircle
          aria-hidden
          className="size-4.5 animate-spin motion-reduce:animate-none"
        />
      ) : (
        <Mic aria-hidden className={cn('size-4.5', pagesOff && 'opacity-50')} />
      )}
    </IconButton>
  )
}

/** Why the stand-in could not add voice, over the field it was asked from. */
export function VoiceSetupFailure() {
  const setup = useVoiceSetup()
  if (setup.phase !== 'failed') return null
  return (
    <div className="mb-2">
      <FolderNotice
        tone="alert"
        problem={{
          title: 'Voice could not be set up',
          detail: asSentence(setup.error),
        }}
        action={
          <span className="flex gap-2">
            <Button
              variant="outline"
              className="pointer-coarse:h-control-touch"
              onClick={() => void installVoice()}
            >
              Try again
            </Button>
            <Button
              variant="ghost"
              className="pointer-coarse:h-control-touch"
              onClick={dismissVoiceSetup}
            >
              Not now
            </Button>
          </span>
        }
      />
    </div>
  )
}
