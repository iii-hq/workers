/**
 * What a person sees of the surface while the keyboard comes and goes. The host has the camera, so this is one: it does
 * what `surface` of the catalogue says, with the arithmetic the hosts are checked by, in the box that the page's own
 * layout leaves, and tells the script no more than a host does.
 */
import type { CanvasPin, CanvasView } from '@iii-dev/native-ui'
import { types } from '@iii-dev/native-ui/catalog.json'
import {
  barRoom,
  type Camera,
  drag,
  freeArea,
  goTo,
  hold,
  type Inset,
  type Rect,
  regionOf,
  resized,
  type Size,
  type World,
} from '@iii-dev/native-ui/surface'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { boxes, type Node } from './letters'

export const SET = 2
export const VIEW = types.find((type) => type.name === 'Canvas')?.props.find((prop) => prop.name === 'view')?.tag

/** The bar of the screen that is picked: a small button on its plate, in dp. */
const BAR = 32 + 8
/** From the middle of a pin to its edge. */
const DISC = 14

/** What is seen of the world, as a host says it. */
export interface Region extends Rect {
  zoom: number
}

export type Window = { width: number; height: number; windowClass: 'wide' | 'compact' }
export const ORDERS = ['the window', 'surface', 'surface, late', 'class', 'class, late'] as const
export type Order = (typeof ORDERS)[number]

export class Sight {
  camera: Camera = { x: 0, y: 0, zoom: 0 }
  /** Every place the script asked for. */
  readonly asked: CanvasView[] = []
  /** How long after it was asked it says where it is, in ms: the way there, and as long as it is still first. */
  takes = 0
  /** How large another surface has things at first, as when a fold is closed. */
  begins = 0
  /** At how many moments the place that is written about was out of sight. */
  lost = 0
  protected node = 0
  protected size: Size = [0, 0]
  /** The free area as it was laid out last, and all that a view which holds is worked out from. */
  protected area: Rect = { x: 0, y: 0, w: 0, h: 0 }
  private from = ''
  protected holds: CanvasView | null = null
  /** The bar's room that a view which holds has made. */
  private kept = 0
  private read = 0
  private told = ''

  /** The page is `width` dp wide and `height` tall, the app's bar with it. */
  constructor(
    protected readonly host: TestHost,
    protected width: number,
    protected height: number,
    protected readonly letters = 1,
  ) {}

  protected get world(): World {
    const [boards, labels] = [this.host.prop('surface', 'boards'), this.host.prop('surface', 'labels')]
    return { boards: boards ?? [], labels: labels ?? [] } as World
  }
  get free(): Rect {
    return freeArea(this.size, (this.host.prop('surface', 'inset') ?? {}) as Inset)
  }
  /** What is said in one message is one place: the last. */
  protected asks(node: number): CanvasView[] {
    const all = this.host.messages.slice(this.read)
    this.read = this.host.messages.length
    return all.flatMap((message) => {
      const views = (JSON.parse(message) as unknown[][]).filter(
        ([op, id, prop, value]) => op === SET && id === node && prop === VIEW && value !== null,
      )
      return views.slice(-1).map(([, , , value]) => value as CanvasView)
    })
  }
  /** All that says where a view is, but for the view. */
  private get given() {
    const selected = (this.host.prop('surface', 'selected') ?? []) as unknown as string | string[]
    const { slots } = this.host.find('surface') as unknown as Node
    const bar = slots?.bar?.some((one) => one.props?.visible !== false) ? BAR : 0
    return { world: this.world, free: this.free, selected: [selected].flat(), bar }
  }
  protected go(view: CanvasView, isNew = true): void {
    const { given } = this
    if (isNew) this.kept = 0
    this.holds = 'by' in view ? null : view
    this.kept = barRoom(view, { ...given, kept: this.kept })
    this.camera = goTo(view, { ...given, from: this.camera, kept: this.kept }) ?? this.camera
  }
  protected layOut(height: number): void {
    const box = boxes(this.host.tree() as Node, this.width, height, this.letters).get('surface')
    // Another page is over it.
    if (!box) return
    const isResized = `${box}` !== `${this.size}`
    this.size = box
    const from = JSON.stringify(this.given)
    // A view that holds is worked out again with anything it is worked out from: the screens and the bar too.
    if (this.holds && from !== this.from) this.go(this.holds, false)
    else if (isResized) this.camera = resized(this.camera, this.area, this.free, this.world)
    this.from = from
    this.area = this.free
    if (isResized && !this.isSeen()) this.lost++
  }
  /**
   * Everything comes to rest, and the script hears where, until it asks for nothing more. `most`: it hears so many times
   * by now, and what it asked for then is still on its way.
   */
  async rest(most = 9): Promise<void> {
    for (let turn = 0; turn < 9; turn++) {
      const node = this.host.find('surface')?.id as number
      if (node !== this.node) {
        // Another surface, as when a fold is closed: it begins at the view it came with, or shows all.
        this.node = node
        this.size = boxes(this.host.tree() as Node, this.width, this.height, this.letters).get('surface') as Size
        const first = this.asks(node).pop() ?? { all: true }
        this.go('by' in first ? { all: true } : first)
        if ('by' in first) this.go(first)
        this.begins = this.camera.zoom
      } else
        for (const view of this.asks(node)) {
          // A line that is let go of once it is there moves nothing.
          const last = this.asked[this.asked.length - 1]
          const isLetGo = 'by' in view && view.by === 1 && last && 'h' in last && last.h === 1
          if (!isLetGo) this.asked.push(view)
          this.go(view)
        }
      this.layOut(this.height)
      this.camera = hold(this.camera, this.world, this.free)
      const region = regionOf(this.camera, this.free)
      if (`${region}` === this.told) return
      this.told = `${region}`
      if (this.takes) await this.host.tick(this.takes)
      await this.host.region('surface', region)
      await this.host.settle()
      if (turn + 1 >= most) return
    }
    throw new Error('the surface never comes to rest')
  }
  /**
   * The window is another. All three hosts lay out what there is in it at once, tell of the class and of the size it has
   * now, and of the size again a moment later when it was told of just before; where the surface is they say 150 ms after
   * it moved last. So what the script hears first is any of these, and `late`: its answer to that isn't there yet when
   * the next one comes.
   */
  async window(env: Window, order: Order, less = 0): Promise<void> {
    const { width, height, ...is } = env
    const lay = () => {
      this.width = width - less
      this.height = height
    }
    if (order.startsWith('surface')) {
      lay()
      await this.rest(order.endsWith('late') ? 1 : 9)
    }
    if (order.startsWith('class')) {
      await this.host.env(is as never)
      lay()
      await this.rest(order.endsWith('late') ? 1 : 9)
    }
    await this.host.env(env as never)
    lay()
    await this.rest()
  }
  /** It goes where it was asked to, and doesn't say so yet. */
  hear(): void {
    for (const view of this.asks(this.node)) this.go(view)
  }
  /** It says now where it still is, or was a moment ago. */
  async still(): Promise<void> {
    await this.host.region('surface', regionOf({ ...this.camera, x: this.camera.x - 1 }, this.free))
  }
  /** It says now where it was before it heard of anything: all of it was to be seen. */
  async before(): Promise<void> {
    this.size = boxes(this.host.tree() as Node, this.width, this.height, this.letters).get('surface') as Size
    const at = goTo({ all: true }, { ...this.given, from: this.camera, kept: 0 }) as Camera
    await this.host.region('surface', regionOf(at, this.free))
  }
  /** The keyboard comes or goes, over a few frames: the page is that tall then. */
  async page(height: number, width = this.width): Promise<void> {
    const from = this.height
    if (width === this.width) for (const part of [0.3, 0.7]) this.layOut(from + (height - from) * part)
    this.width = width
    this.height = height
    await this.rest()
  }
  /** A finger moves it by (x, y) dp. */
  async drag(x: number, y: number): Promise<void> {
    this.holds = null
    this.camera = drag(this.camera, [x, y], this.world, this.free)
    await this.rest()
  }
  /** Two fingers make it `n` times as large, around the middle. */
  async enlarge(n: number): Promise<void> {
    this.go({ by: n })
    await this.rest()
  }
  get region(): Region {
    const [x, y, w, h, zoom] = regionOf(this.camera, this.free)
    return { x, y, w, h, zoom }
  }
  /** The pin of the note being written: where it is in the world, and its screen. */
  pin(): { board: Rect; at: { x: number; y: number } } | null {
    const pin = ((this.host.prop('surface', 'pins') ?? []) as CanvasPin[]).find((one) => one.id === 'writing')
    const board = this.world.boards.find((b) => b.id === pin?.board)
    return pin && board ? { board, at: { x: board.x + pin.x * board.w, y: board.y + pin.y * board.h } } : null
  }
  /** All of its disc, or as much of it as `disc` dp around its middle. */
  isSeen(disc = DISC): boolean {
    const [at, { x, y, w, h, zoom }] = [this.pin()?.at, this.region]
    // What is a hair's breadth out is a number's rounding.
    const r = (disc - 0.5) / zoom
    return !!at && at.x - r > x && at.x + r < x + w && at.y - r > y && at.y + r < y + h
  }
  /** A place of a screen that is `dp` over the lower edge of the surface, behind the zoom: seen, and not in what is free. */
  low(dp: number): [board: string, x: number, y: number] {
    const { x, w, y, h, zoom } = this.region
    const at = y + h + (this.size[1] - h * zoom - dp) / zoom
    const on = this.world.boards.find((b) => b.x < x + w && b.x + b.w > x && b.y < at && b.y + b.h > at)
    if (!on) throw new Error('no screen is there')
    const [from, to] = [Math.max(x, on.x), Math.min(x + w, on.x + on.w)]
    return [on.id, ((from + to) / 2 - on.x) / on.w, (at - on.y) / on.h]
  }
  /** Nothing but the largest screen is to be seen. */
  async fill(): Promise<void> {
    const on = [...this.world.boards].sort((a, b) => b.w * b.h - a.w * a.h)[0]
    const zoom = 1.05 * Math.max(this.size[0] / on.w, this.size[1] / on.h)
    const [w, h] = this.size.map((all) => all / zoom)
    this.camera = { x: on.x + (on.w - w) / 2, y: on.y + (on.h - h) / 2, zoom }
    await this.drag(0, 0)
  }
  /** What a host says of a tap so far from the start and from the lower edge of the surface, in dp. */
  spot(x: number, up: number): [board: string | null, x: number, y: number] {
    const { x: wx, y: wy } = {
      x: this.camera.x + x / this.camera.zoom,
      y: this.camera.y + (this.size[1] - up) / this.camera.zoom,
    }
    const on = this.world.boards.find((b) => wx >= b.x && wx <= b.x + b.w && wy >= b.y && wy <= b.y + b.h)
    return on ? [on.id, (wx - on.x) / on.w, (wy - on.y) / on.h] : [null, wx, wy]
  }
  /** The place of a screen that is nearest to one of what is seen, in fractions of that. */
  nearest(x: number, y: number): [board: string, x: number, y: number] {
    const seen = this.region
    const [wx, wy] = [seen.x + x * seen.w, seen.y + y * seen.h]
    const all = this.world.boards.flatMap((b) => {
      const [left, top] = [Math.max(b.x, seen.x), Math.max(b.y, seen.y)]
      const [right, end] = [Math.min(b.x + b.w, seen.x + seen.w), Math.min(b.y + b.h, seen.y + seen.h)]
      // A finger needs some of it.
      const least = 12 / seen.zoom
      if (right - left < least || end - top < least) return []
      const px = Math.max(left + least / 2, Math.min(wx, right - least / 2))
      const py = Math.max(top + least / 2, Math.min(wy, end - least / 2))
      return [{ on: b, px, py, far: Math.hypot(px - wx, py - wy) }]
    })
    const { on, px, py } = all.sort((a, b) => a.far - b.far)[0]
    return [on.id, (px - on.x) / on.w, (py - on.y) / on.h]
  }
}
