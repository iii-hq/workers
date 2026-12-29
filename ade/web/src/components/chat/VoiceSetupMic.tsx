import { LoaderCircle, Mic } from '@iii-workers/icons'
import { IconButton } from '@/components/ui/IconButton'
import { useWorkerPagesOff, WORKER_PAGES_OFF } from '@/lib/ui-slots'
import { cn } from '@/lib/utils'
import { installVoice, useVoiceSetup } from '@/lib/voice-setup'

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
      : setup.phase === 'failed'
        ? `Voice could not be set up: ${setup.error}. Click to try again`
        : 'Dictate'
  return (
    <IconButton
      label={installing ? 'Setting up voice' : 'Dictate'}
      tooltip={tooltip}
      tooltipSide="top"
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
          className="size-4 animate-spin motion-reduce:animate-none"
        />
      ) : (
        <Mic aria-hidden className={cn('size-4', pagesOff && 'opacity-50')} />
      )}
    </IconButton>
  )
}
