import {
  CircleAlert,
  CircleCheck,
  CircleStop,
  Eye,
  Folder,
  GitBranch,
  Hand,
  Loader2,
} from '@iii-workers/icons'
import { cn } from '@/lib/utils'
import type { RowGlyph, RowPlace, RowState, RowTone } from './row-state'

const GLYPHS: Record<Exclude<RowGlyph, 'spinner'>, typeof Hand> = {
  hand: Hand,
  alert: CircleAlert,
  check: CircleCheck,
  eye: Eye,
  stop: CircleStop,
}

const TONES: Record<RowTone, string> = {
  attention: 'font-medium text-attention',
  alert: 'text-alert',
  ok: 'text-ok',
  quiet: '',
}

/** The state's own glyph: a turning arc while the agent works. */
export function RowStateGlyph({
  glyph,
  tone,
}: {
  glyph: RowGlyph
  tone: RowTone
}) {
  const Icon = glyph === 'spinner' ? Loader2 : GLYPHS[glyph]
  return (
    <Icon
      aria-hidden
      data-row-glyph={glyph}
      className={cn(
        'conversation-row__glyph',
        glyph === 'spinner' && 'animate-spin motion-reduce:animate-none',
        TONES[tone],
      )}
    />
  )
}

/**
 * A chat's second line. What it needs or how it ended, in words, when there
 * is something to say; otherwise where it runs and on which model. The list
 * that is the whole phone screen has room for folder and branch together;
 * the sidebar names the branch, and the folder where no heading does.
 */
export function RowSecondLine({
  state,
  place,
  model,
  narrow,
  showFolder,
}: {
  state: RowState
  place: RowPlace
  model: string | null
  narrow: boolean
  /** No heading above the row names its folder (the sidebar only). */
  showFolder: boolean
}) {
  const glyph = state.glyph ? (
    <RowStateGlyph glyph={state.glyph} tone={state.tone} />
  ) : null
  if (state.text) {
    return (
      <span
        data-row-state={state.tone}
        className={cn('conversation-row__second', TONES[state.tone])}
      >
        {glyph}
        <span className="truncate">{state.text}</span>
      </span>
    )
  }
  const { folder, branch } = place
  if (narrow) {
    return (
      <span className="conversation-row__second">
        {glyph}
        {folder ? (
          <span className="flex max-w-48 min-w-0 shrink-0 items-center gap-1 rounded-sm bg-muted px-1.5">
            <Folder aria-hidden className="conversation-row__glyph" />
            <span className={cn('truncate', branch && 'max-w-24 shrink-0')}>
              {folder}
            </span>
            {branch ? (
              <>
                <GitBranch aria-hidden className="conversation-row__glyph" />
                <span className="min-w-0 truncate">{branch}</span>
              </>
            ) : null}
          </span>
        ) : null}
        <span className="truncate">
          {model ?? (folder ? null : 'No folder')}
        </span>
      </span>
    )
  }
  const where = [showFolder ? folder : null, branch].filter(Boolean)
  const words = [
    ...where,
    // The model is news while it works, and all there is without a place.
    state.glyph === 'spinner' || where.length === 0 ? model : null,
  ].filter(Boolean)
  const PlaceIcon = branch ? GitBranch : where.length > 0 ? Folder : null
  return (
    <span className="conversation-row__second">
      {glyph ??
        (PlaceIcon ? (
          <PlaceIcon aria-hidden className="conversation-row__glyph" />
        ) : null)}
      <span className="truncate">{words.join(' · ') || 'No folder'}</span>
    </span>
  )
}
