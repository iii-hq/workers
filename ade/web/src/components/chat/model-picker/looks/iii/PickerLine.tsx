import { ChevronDown, ChevronUp } from '@iii-workers/icons'
import { type RefObject, useEffect, useRef } from 'react'
import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'
import { acrossTo, downTo, type Spot, withinEdges } from './picker-line'

const EDGE = 3
/** From the popup's edge, right of what the rows hold. */
const SIDE = 6
const LIST = '[data-line-list]'

/**
 * One line through what is set: harness, model, level. A dotted one shows what
 * is only looked at. It reads where the rows are and writes its own path, so
 * that no row has to know about it: they say who they are in `data-line-*`.
 */
export function PickerLine({
  within,
}: {
  within: RefObject<HTMLElement | null>
}) {
  const svgRef = useRef<SVGSVGElement>(null)
  const stubRef = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    const root = within.current
    const svg = svgRef.current
    const stub = stubRef.current
    if (!root || !svg || !stub) return
    let frame = 0
    let before = ''
    const draw = () => {
      frame = 0
      const lines = measure(root)
      const paths = [lines.model, lines.level, lines.look]
      // It glides to another choice, and sticks to its rows while they scroll.
      svg.toggleAttribute('data-glides', before !== '' && before !== lines.set)
      before = lines.set
      for (const [index, path] of paths.entries()) {
        const line = svg.children[index]
        if (path) line?.setAttribute('d', path)
        line?.toggleAttribute('data-off', !path)
      }
      root.toggleAttribute('data-line-whole', Boolean(lines.level))
      stub.hidden = !lines.away
      if (lines.away) {
        stub.dataset.away = lines.away.to
        stub.style.setProperty('--stub-x', `${lines.away.x}px`)
        stub.style.setProperty('--stub-y', `${lines.away.y}px`)
      }
    }
    const later = () => {
      if (!frame) frame = requestAnimationFrame(draw)
    }
    const changes = new MutationObserver((records) => {
      // Its own way back moves with the line.
      if (records.some(({ target }) => target !== stub)) later()
    })
    changes.observe(root, {
      subtree: true,
      childList: true,
      attributeFilter: [
        'aria-checked',
        'aria-pressed',
        'data-highlighted',
        'data-line-model',
        'data-line-harness',
        'data-line-list',
        // Where a row of the list stands.
        'style',
      ],
    })
    const sizes = new ResizeObserver(later)
    sizes.observe(root)
    // Capture: a list's scrolling does not bubble.
    root.addEventListener('scroll', later, { capture: true, passive: true })
    // With reduced motion every change is a transition, if a very short one:
    // a row that moved is in its new place only after it.
    root.addEventListener('transitionend', later)
    later()
    return () => {
      cancelAnimationFrame(frame)
      changes.disconnect()
      sizes.disconnect()
      root.removeEventListener('scroll', later, { capture: true })
      root.removeEventListener('transitionend', later)
    }
  }, [within])

  return (
    <>
      <svg
        ref={svgRef}
        aria-hidden="true"
        data-picker-line
        className="group/line pointer-events-none absolute inset-0 size-full fill-none stroke-current text-ink/60"
        strokeWidth={1.25}
      >
        <path className={LINE} data-off="" />
        <path className={LINE} data-off="" />
        <path
          className="data-off:opacity-0 [stroke-dasharray:1.5_4] [stroke-linecap:round]"
          data-off=""
        />
      </svg>
      <Pressable
        ref={stubRef}
        type="button"
        hidden
        tabIndex={-1}
        aria-label="Show the chosen model"
        // The search keeps the focus: the arrows go on from there.
        onMouseDown={(event) => event.preventDefault()}
        onClick={() => {
          const list = within.current?.querySelector<HTMLElement>(LIST)
          list?.scrollTo({
            top: Number(list.dataset.lineList) - list.clientHeight / 2,
          })
        }}
        className="group/stub absolute top-(--stub-y) left-(--stub-x) z-20 flex size-6 -translate-y-1/2 cursor-pointer items-center justify-center rounded-sm text-ink/75 outline-none hover:text-ink pointer-coarse:size-11 [&[hidden]]:hidden"
      >
        <ChevronUp
          aria-hidden
          className="size-4 group-data-[away=below]/stub:hidden"
        />
        <ChevronDown
          aria-hidden
          className="size-4 group-data-[away=above]/stub:hidden"
        />
      </Pressable>
    </>
  )
}

const LINE = cn(
  'data-off:opacity-0',
  'group-data-glides/line:transition-all group-data-glides/line:duration-200 group-data-glides/line:ease-out motion-reduce:transition-none!',
)

interface Lines {
  model: string | null
  level: string | null
  look: string | null
  away: { x: number; y: number; to: 'above' | 'below' } | null
  /** Who the line goes through. */
  set: string
}

function measure(root: HTMLElement): Lines {
  const frame = root.getBoundingClientRect()
  // The popup opens a little smaller, and grows.
  const scale = root.offsetWidth ? frame.width / root.offsetWidth : 1
  const find = (selector: string) => root.querySelector<HTMLElement>(selector)
  const boxOf = (element: Element) => {
    const box = element.getBoundingClientRect()
    return {
      left: (box.left - frame.left) / scale,
      right: (box.right - frame.left) / scale,
      top: (box.top - frame.top) / scale,
      bottom: (box.bottom - frame.top) / scale,
    }
  }
  const spotOf = (row: Element): Spot => {
    const start = boxOf(row.querySelector('[data-line-start]') ?? row).left
    const said = [...row.querySelectorAll('[data-line-end]')].map(boxOf)
    const top = said[0]?.top ?? boxOf(row).top
    return {
      start,
      end: Math.max(start, ...said.map((box) => box.right)) + 8,
      // The first line of a name that has two.
      y: top + Math.min((said[0]?.bottom ?? top) - top, 20) / 2,
    }
  }

  const list = find(LIST)
  const sight = list && boxOf(list)
  const inSight = (spot: Spot, edges = sight) =>
    edges
      ? {
          ...spot,
          ...withinEdges(spot.y, edges.top + EDGE, edges.bottom - EDGE),
        }
      : { ...spot, hidden: null }

  const harness = find('[data-line-harness="set"]')
  const model = find('[data-line-model="set"]')
  const level = find('[data-effort-level][aria-checked="true"]')
  // One far off is not drawn; its list says where it would be.
  const far = list?.dataset.lineList ? Number(list.dataset.lineList) : null
  const anyRow = find('[data-model-option]')
  const at = model
    ? spotOf(model)
    : list && sight && anyRow && far !== null
      ? {
          start: spotOf(anyRow).start,
          end: spotOf(anyRow).start,
          y: sight.top - list.scrollTop + far,
        }
      : null

  const lines: Lines = {
    model: null,
    level: null,
    look: null,
    away: null,
    set: [
      harness?.dataset.modelPickerProvider,
      model?.dataset.modelOption,
      level?.dataset.effortLevel,
    ].join('\n'),
  }
  if (at) {
    const chosen = inSight(at)
    if (chosen.hidden) {
      lines.away = { x: chosen.start - 4, y: chosen.y, to: chosen.hidden }
      chosen.end = chosen.start + 20
    }
    if (harness) lines.model = acrossTo(spotOf(harness), chosen)
    if (level) {
      const column = level.closest('[data-effort-list]')
      const wanted = inSight(spotOf(level), column ? boxOf(column) : null)
      const below = column && sight && boxOf(column).top >= sight.bottom - 1
      lines.level = below
        ? downTo(chosen, wanted, root.offsetWidth - SIDE)
        : acrossTo(chosen, wanted)
    }
  }

  // Looked at: the marked row's harness, or the first row of another one's.
  const open = find(
    '[data-model-picker-provider] [aria-pressed="true"]',
  )?.closest<HTMLElement>('[data-model-picker-provider]')
  const marked =
    find('[data-model-option][data-highlighted]') ??
    (open?.dataset.lineHarness === 'other' ? anyRow : null)
  const from =
    marked &&
    [
      ...root.querySelectorAll<HTMLElement>('[data-model-picker-provider]'),
    ].find((one) => one.dataset.modelPickerProvider === marked.dataset.lineOf)
  if (marked && from && marked !== model && (from !== harness || !at)) {
    const spot = inSight(spotOf(marked))
    if (!spot.hidden) lines.look = acrossTo(spotOf(from), spot)
  }
  return lines
}
