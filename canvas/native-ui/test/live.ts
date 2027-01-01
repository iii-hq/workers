/**
 * The surface as it goes on in time: a view is a way of 300 ms, it says where it is once it has been still for 150, a
 * first look at it takes as long as the phone needs to draw all of it, and the script hears of everything a while later.
 * So a window can change at any moment of it.
 */
import { type Camera, drag, regionOf, type Size } from '@iii-dev/native-ui/surface'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { Held } from './fake'
import { boxes, type Node } from './letters'
import { Sight, type Window } from './sight'

const WAY = 300
const STILL = 150
/** How finely the time goes. */
const STEP = 20

/** The worker's answers, each so long after it was asked: `takes`, in ms. */
export class Slow extends Held {
  now = 0
  private on: { at: number; answer: () => void }[] = []
  constructor(readonly takes: Record<string, number>) {
    super([])
  }
  override pass(fn: string, said: unknown): unknown {
    const ms = this.takes[fn]
    if (ms === undefined) return said
    return new Promise((resolve) => this.on.push({ at: this.now + ms, answer: () => resolve(said) }))
  }
  to(now: number): void {
    this.now = now
    for (const one of this.on.filter(({ at }) => at <= now)) one.answer()
    this.on = this.on.filter(({ at }) => at > now)
  }
}

/** In ms: how long a new surface takes to be there, and what is said to the script. `sizes`: a window's size comes so much later than its class. */
export interface Phone {
  builds: number
  hears: number
  sizes: number
}

export class Live extends Sight {
  private now = 0
  private way: { camera: Camera; at: number } | null = null
  private restsAt: number | null = null
  private busy = 0
  private first: { node: number; view: ReturnType<Live['asks']>[number] } | null = null
  private saidOf = ''
  private says: { at: number; key: string; say: () => Promise<unknown> }[] = []

  constructor(
    host: TestHost,
    { width, height }: Window,
    private readonly phone: Phone,
    private readonly worker = new Slow({}),
  ) {
    super(host, width, height)
  }

  /** So many ms go by. */
  async pass(ms: number): Promise<void> {
    for (const end = this.now + ms; this.now < end; ) {
      this.now += STEP
      this.worker.to(this.now)
      await this.host.tick(STEP)
      for (let next = this.due(); next; next = this.due()) await next.say()
      if (this.now >= this.busy) this.frame()
    }
  }
  private due() {
    const i = this.says.findIndex(({ at }) => at <= this.now)
    return i < 0 ? undefined : this.says.splice(i, 1)[0]
  }
  /** Once more with the same key, before it was heard: the last one is heard, in the place of the first. */
  private say(key: string, say: () => Promise<unknown>, later = 0): void {
    const was = this.says.find((one) => one.key === key)
    if (was) was.say = say
    else this.says.push({ at: this.now + this.phone.hears + later, key, say })
  }
  /** The window is another: what is in it is laid out for it at once, and the script hears of it. */
  turn({ windowClass, width, height }: Window): void {
    this.width = width
    this.height = height
    this.say('class', () => this.host.env({ windowClass }))
    this.say('size', () => this.host.env({ width, height } as never), this.phone.sizes)
  }
  /** It is there to be moved. */
  get isThere(): boolean {
    return this.region.w > 0 && this.host.findAll('surface')[0]?.id === this.node
  }
  /** Where it is just now, on its way or there. */
  private seen(): Camera {
    if (!this.way) return this.camera
    const far = Math.min(1, (this.now - this.way.at) / WAY)
    const part = 1 - (1 - far) ** 3
    const [a, b] = [this.way.camera, this.camera]
    const at = (from: number, to: number) => from + (to - from) * part
    return { x: at(a.x, b.x), y: at(a.y, b.y), zoom: at(a.zoom, b.zoom) }
  }
  private frame(): void {
    const node = this.host.findAll('surface')[0]?.id
    if (node === undefined) return
    if (node !== this.node) {
      if (this.first?.node !== node) {
        this.first = { node, view: this.asks(node).pop() ?? { all: true } }
        this.busy = this.now + this.phone.builds
        if (this.phone.builds) return
      }
      this.node = node
      this.size = boxes(this.host.tree() as Node, this.width, this.height, 1).get('surface') as Size
      this.way = null
      this.restsAt = null
      this.saidOf = ''
      this.go('by' in this.first.view ? { all: true } : this.first.view)
      if ('by' in this.first.view) this.go(this.first.view)
      this.layOut(this.height)
      this.begins = this.camera.zoom
      this.tell()
      return
    }
    for (const view of this.asks(node)) {
      const camera = this.seen()
      this.asked.push(view)
      this.go(view)
      this.way = `${Object.values(camera)}` === `${Object.values(this.camera)}` ? null : { camera, at: this.now }
      if (this.way) this.restsAt = this.now + WAY + STILL
    }
    const was = `${this.size}`
    this.layOut(this.height)
    if (was !== `${this.size}`) {
      // What was on its way is there.
      this.way = null
      this.restsAt = this.now + STILL
    }
    if (this.way && this.now - this.way.at >= WAY) this.way = null
    if (this.restsAt !== null && this.now >= this.restsAt) {
      this.restsAt = null
      this.tell()
    }
  }
  private tell(): void {
    const region = regionOf(this.camera, this.free)
    if (`${region}` === this.saidOf) return
    this.saidOf = `${region}`
    const { node } = this
    this.say(`region ${node}`, async () => {
      // Nobody hears what is said of a surface that is gone.
      if (this.host.findAll('surface')[0]?.id === node) await this.host.region('surface', region)
    })
  }
  /** A finger moves it by (x, y) dp, and lets it go. */
  override async drag(x: number, y: number): Promise<void> {
    this.camera = drag(this.seen(), [x, y], this.world, this.free)
    this.letGo()
  }
  override async enlarge(n: number): Promise<void> {
    this.camera = this.seen()
    this.go({ by: n })
    this.letGo()
  }
  private letGo(): void {
    this.holds = null
    this.way = null
    this.restsAt = this.now + STILL
  }
}
