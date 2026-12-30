import { Check, GripVertical, Plus, X } from '@iii-workers/icons'
import { type CSSProperties, type DragEvent, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  Dialog,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import { eyebrowClassName } from '@/components/ui/Eyebrow'
import { PanelDialogContent } from '@/components/ui/FormDialog'
import { IconButton } from '@/components/ui/IconButton'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import { ConnectionIcon } from '../../../ModelIdentity'
import { ModelMark } from '../../../ModelMark'
import { providerForModel } from '../../../model-picker-presentation'
import type { ModelEsque } from '../../providerIconUtils'
import type { ManageProps } from '../look'

/** As many as stand in the picker before "All models". */
const SLOTS = 5
const CARD = 'rounded-md bg-panel-raised ring-1 ring-border dark:ring-edge'

function Mark({ model, className }: { model: ModelEsque; className: string }) {
  return (
    <ModelMark
      modelId={model.slug}
      modelLabel={model.name}
      providerId={model.maker ?? providerForModel(model.slug)}
      providerIconSvg={model.providerIcon}
      providerLabel={model.provider ?? model.name}
      className={className}
    />
  )
}

/**
 * Every model, by who serves it, and the first five across the top: dragged
 * there, moved among each other, or starred and unstarred by a click.
 */
export function ManageModels({
  onClose,
  harness,
  models,
  starred,
  onToggle,
  onPlace,
  onAddProvider,
}: ManageProps) {
  const [query, setQuery] = useState('')
  const [dragged, setDragged] = useState<string | null>(null)
  const [over, setOver] = useState<number | null>(null)
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  const found = models.filter(({ name, slug, provider }) =>
    words.every((word) =>
      `${name} ${slug} ${provider ?? ''}`.toLowerCase().includes(word),
    ),
  )
  const makers = new Map<string, ModelEsque[]>()
  for (const model of found) {
    const maker = model.provider ?? harness
    makers.set(maker, [...(makers.get(maker) ?? []), model])
  }
  const isStarred = (slug: string) =>
    starred.some(({ model }) => model.slug === slug)
  const endDrag = () => {
    setDragged(null)
    setOver(null)
  }
  const dragOf = (slug: string) => ({
    draggable: true,
    onDragStart: (event: DragEvent) => {
      event.dataTransfer.setData('text/plain', slug)
      event.dataTransfer.effectAllowed = 'move'
      setDragged(slug)
    },
    onDragEnd: endDrag,
  })
  return (
    <Dialog open onOpenChange={(open) => (open ? null : onClose())}>
      <PanelDialogContent
        data-model-picker-manage
        style={{ '--dialog-max-width': '64rem' } as CSSProperties}
        className="@container flex h-[min(88dvh,900px)] flex-col overflow-hidden"
      >
        <div className="flex shrink-0 flex-wrap items-start gap-x-6 gap-y-3 px-6 pt-5 pr-14 pb-4 @max-md:px-4 @max-md:pr-14">
          <DialogHeader className="min-w-48 flex-1">
            <DialogTitle>Models</DialogTitle>
            <DialogDescription>
              The first five starred ones stand in the picker for {harness}.
            </DialogDescription>
          </DialogHeader>
          <div className="flex max-w-full items-center gap-2 @max-md:w-full">
            <Input
              type="search"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              onKeyDown={(event) => {
                // The first Escape clears the words, the next one closes.
                if (event.key !== 'Escape' || !query) return
                event.preventDefault()
                event.stopPropagation()
                setQuery('')
              }}
              placeholder="Search models"
              aria-label="Search models"
              className="w-56 @max-md:w-auto @max-md:flex-1"
            />
            {onAddProvider ? (
              <Button type="button" variant="secondary" onClick={onAddProvider}>
                <Plus aria-hidden />
                Add provider
              </Button>
            ) : null}
          </div>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-6 pb-6 @max-md:px-4">
          <ol
            aria-label="Models in the picker"
            className="sticky top-0 z-10 grid grid-cols-5 gap-3 bg-dialog-surface pb-4 @max-3xl:grid-cols-3 @max-md:static @max-md:grid-cols-1 @max-md:gap-2"
          >
            {Array.from({ length: SLOTS }, (_, at) => {
              const star = starred[at]
              return (
                <li
                  key={star?.model.slug ?? `empty-${at}`}
                  data-model-slot={at}
                  {...(star ? dragOf(star.model.slug) : {})}
                  onDragOver={(event) => {
                    event.preventDefault()
                    setOver(at)
                  }}
                  onDragLeave={() => setOver(null)}
                  onDrop={(event) => {
                    event.preventDefault()
                    if (dragged) onPlace(dragged, Math.min(at, starred.length))
                    endDrag()
                  }}
                  className={cn(
                    'group relative flex h-28 flex-col items-center justify-center gap-1.5 rounded-xl border border-border p-3 text-center text-sm dark:border-edge @max-md:h-12 @max-md:flex-row @max-md:justify-start @max-md:gap-3 @max-md:py-0',
                    star
                      ? 'cursor-grab bg-panel-raised'
                      : 'border-dashed text-ink-faint @max-md:hidden',
                    over === at && 'bg-surface-hover',
                    star && star.model.slug === dragged && 'opacity-50',
                  )}
                >
                  {star ? (
                    <>
                      <Mark model={star.model} className="size-6 shrink-0" />
                      <span className="max-w-full truncate text-ink">
                        {star.model.name}
                      </span>
                      <span className={cn(eyebrowClassName, '@max-md:ml-auto')}>
                        {star.startsAt}
                      </span>
                      <span className="absolute top-1.5 right-1.5 opacity-0 group-hover:opacity-100 has-focus-visible:opacity-100 pointer-coarse:opacity-100 @max-md:static">
                        <IconButton
                          label={`Remove star: ${star.model.name}`}
                          size="sm"
                          onClick={() => onToggle(star.model.slug)}
                        >
                          <X aria-hidden className="size-4" />
                        </IconButton>
                      </span>
                    </>
                  ) : (
                    'Drop a model here'
                  )}
                </li>
              )
            })}
          </ol>
          <div className="grid items-start gap-x-6 gap-y-8 [grid-template-columns:repeat(auto-fill,minmax(14rem,1fr))]">
            {[...makers].map(([maker, its]) => (
              <section key={maker} aria-label={maker} className="min-w-0">
                <h3 className="mb-3 flex h-6 items-center gap-2 text-sm text-ink-faint">
                  {its[0] ? (
                    <Mark model={its[0]} className="size-4 shrink-0" />
                  ) : null}
                  <span className="min-w-0 truncate">{maker}</span>
                  {its[0]?.paidBy ? (
                    <ConnectionIcon kind={its[0].paidBy} />
                  ) : null}
                </h3>
                <ul className="flex flex-col gap-2">
                  {its.map((model) => (
                    <li
                      key={model.slug}
                      {...dragOf(model.slug)}
                      className={cn(
                        CARD,
                        'flex h-11 cursor-grab items-center pr-3',
                        dragged === model.slug && 'opacity-50',
                      )}
                    >
                      <Pressable
                        type="button"
                        aria-pressed={isStarred(model.slug)}
                        aria-label={`Star: ${model.name}`}
                        onClick={() => onToggle(model.slug)}
                        className="flex h-full min-w-0 flex-1 cursor-pointer items-center gap-2 rounded-md pl-3 text-left text-sm text-ink"
                      >
                        <span className="min-w-0 truncate">{model.name}</span>
                        {isStarred(model.slug) ? (
                          <Check aria-hidden className="size-4 shrink-0" />
                        ) : null}
                      </Pressable>
                      <GripVertical
                        aria-hidden
                        className="size-4 shrink-0 text-ink-ghost @max-md:hidden"
                      />
                    </li>
                  ))}
                </ul>
              </section>
            ))}
          </div>
          {found.length === 0 ? (
            <p className="py-10 text-center text-sm text-ink-faint">
              No model matches &ldquo;{query.trim()}&rdquo;.
            </p>
          ) : null}
        </div>
      </PanelDialogContent>
    </Dialog>
  )
}
