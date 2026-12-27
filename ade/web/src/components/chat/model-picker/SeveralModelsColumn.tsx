import { HarnessMark } from '../HarnessMark'
import type { ChosenModel } from './types'

/** In place of the effort column while several models are asked: which ones,
 *  each with the level it starts at. */
export function SeveralModelsColumn({
  models,
}: {
  models: ReadonlyArray<ChosenModel>
}) {
  return (
    <>
      {/* The same box as the effort column's, so the rule across the popup stays. */}
      <div className="shrink-0 px-3 pt-2.5">
        <div className="flex h-8.25 -translate-y-px items-center border-b border-border/70 pb-1.5 text-muted-foreground text-sm">
          {models.length} models
        </div>
      </div>
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto px-2 pt-2.5 pb-1.5">
        <ul
          aria-label="Models that are asked"
          className="flex flex-col gap-0.5"
        >
          {models.map(({ harness, model, entry, name, level }) => (
            <li
              key={`${harness}/${model}`}
              className="flex min-h-8 items-center gap-2 px-2 text-sm"
            >
              <HarnessMark harness={entry} className="size-4 shrink-0" />
              <span dir="auto" className="min-w-0 flex-1 truncate" title={name}>
                {name}
              </span>
              {level ? (
                <span className="shrink-0 text-muted-foreground text-xs">
                  {level}
                </span>
              ) : null}
            </li>
          ))}
        </ul>
        <p className="px-2 pt-2 text-muted-foreground text-xs">
          Each gets the message in a chat of its own, in its own worktree.
        </p>
      </div>
    </>
  )
}
