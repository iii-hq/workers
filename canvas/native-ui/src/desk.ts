/**
 * An open canvas as the person has it: what is picked, the note being
 * written, the round looked at, where the surface goes. The phone and the
 * wide window draw the same desk, so a fold that opens keeps everything.
 */

import {
  type Board,
  type CanvasCursor,
  type CanvasLabel,
  type CanvasPin,
  type CanvasPlaying,
  type CanvasView,
  createEffect,
  createMemo,
  createSignal,
  iii,
  type JsonObject,
  on,
  onCleanup,
  useContext,
} from '@iii-dev/native-ui'
import { copy, open, type Spot, seen, share } from './actions'
import { useAsked, useDrawing, usePast, useRound } from './drawing'
import { useFind } from './find'
import { grows, isLying, keysAreOpen, keysTake, keysTook, noKeys, noSide, overWidth, sideTakes } from './fit'
import { type BoardView, type Changed, type Drawing, type Note, obj, type Round, str } from './model/api'
import { askingRound, isOver, newestRound, questionsOf, versionOf } from './model/asked'
import {
  doneLook,
  firstLook,
  inSight,
  inView,
  isLineOf,
  lineAt,
  mapCovers,
  nameZoom,
  type Region,
  restsAt,
  type Size,
  ZOOM_ROOM,
} from './model/look'
import { agentName, noteWhere, pinState } from './model/words'
import { answer, type Unfinished, useNotebook } from './pen'
import { atHome, isPutAway, keep, keepAtHome, kept, OnScreen, putAway, readHome, toast } from './store'

/** draft: notes to write and send. sent: they are being read or drawn. done: what came of them. past: an earlier round. */
export type Stage = 'draft' | 'sent' | 'done' | 'past'

export type Desk = ReturnType<typeof useDesk>

/** A note about a whole screen has its pin at the screen's top end. */
const CORNER = { x: 0.92, y: 0.04 }
const WRITING = 'writing'
/** Pins that are all told at once, and the most a surface takes with those and the one being written. */
const MANY = 100
const MOST_PINS = 390
/** On a phone, how far from the middle a place may be that is seen over the keyboard, in dp: with large letters there is little. */
const OFF_MIDDLE = 48
/** Of a wide page: its bar, and the rounds under the surface. */
const [BAR, ROUNDS] = [56, 85]
/** Of what one writes with over the surface: its margins, and as much to the place it is about. */
const OVER = 2 * 12 + 16
/** A surface says where it is once it is still for so long: what it says sooner after it was asked, it said before. */
const LATE = 150
/** A surface is narrower only while its window is laid out anew: what is looked at isn't worked out for that. */
const NARROWEST = 300
/** A step takes no longer, with that. */
const STEPPED = 600
/** No keyboard comes that isn't there by then. */
const NO_KEYS = 1_500
/** Between two steps of the first drawing seen again; all of it takes no longer than `WATCH`. */
const STEP = 1_100
const WATCH = 14_000

/** This device was told how a kept screen comes to Home. */
const TOLD = 'home told'

export function useDesk(id: string, params: JsonObject) {
  const shown = useContext(OnScreen)
  const { drawing, error, gone, reload } = useDrawing(id)
  readHome()
  const [selected, select] = createSignal<string | null>(null)
  const [aiming, aim] = createSignal(false)
  const { writing, words, setWords, drafts, cancel, aside, putAside, unask, ...book } = useNotebook(id, drawing, reload)
  const [past, setPast] = createSignal<number | null>(null)
  const [held, hold] = createSignal(false)
  const [view, ask] = createSignal<CanvasView | null>(null, { equals: false })
  const [region, setRegion] = createSignal<Region>({ x: 0, y: 0, w: 0, h: 0, zoom: 1 })
  const [playing, setPlaying] = createSignal<string | null>(null)
  const [at, setAt] = createSignal(0)
  const [text, setText] = createSignal('')
  /** The person is typing the words to find. */
  const [looking, setLooking] = createSignal(false)
  /** A round's news put aside here, before the worker says so too. */
  const [seenHere, setSeenHere] = createSignal(0)
  /** The round whose answers were put aside, and are looked at once more. */
  const [reopened, setReopened] = createSignal<number | null>(null)
  const finding = useFind(text, id)
  const before = usePast(id, past)

  const boards = (): readonly BoardView[] => drawing()?.boards ?? []
  const board = (of: string | null): BoardView | undefined => boards().find((b) => b.id === of)
  const picked = () => board(selected())
  const news = () => {
    const said = drawing()?.news
    return said && said.round > seenHere() ? said : null
  }
  const underWay = () => drawing()?.drawing ?? drawing()?.waiting ?? null
  const newest = () => newestRound(drawing())
  /** The round whose answers are there to read: they stay so until the person says otherwise, or sends what comes next. */
  const answered = createMemo((): number | null => {
    if (underWay()) return null
    return news()?.round ?? (reopened() === newest()?.round ? reopened() : null)
  })
  /** While one points or writes, the notes have the place of the answers. */
  const stage = createMemo<Stage>(() => {
    if (past() !== null) return 'past'
    if (underWay()) return 'sent'
    return answered() !== null && !aiming() && !writing() ? 'done' : 'draft'
  })
  const asking = createMemo(() => askingRound(drawing()))
  const round = useRound(
    id,
    () => answered() ?? asking(),
    // The names of its screens change with the canvas too.
    createMemo(() => versionOf(drawing())),
  )
  /** What is asked where one writes the answer. */
  const asked = useAsked({ writing, unask }, drawing, () => round.value()?.notes)
  /** What the agent asked and nobody answered. */
  const questions = createMemo((): readonly Note[] => {
    const read = round.value()
    if (stage() !== 'draft' || writing() || !read || read.round.round !== asking()) return []
    return questionsOf(read.notes, drafts())
  })
  /** The notes the stage is about. */
  const notes = createMemo((): readonly Note[] => {
    const now = stage()
    if (now === 'past') return []
    if (now === 'sent') return underWay()?.notes ?? []
    if (now === 'done') return round.value()?.notes ?? []
    return drafts()
  })
  const last = (): number => drawing()?.rounds[0]?.round ?? 0
  /** The number the notes being written now will have as a round. */
  const next = (): number => last() + 1
  const roundOf = (n: number | null): Round | undefined => drawing()?.rounds.find((r) => r.round === n)

  // ── Being born ────────────────────────────────────────────────────────────

  const firstRound = () => (drawing()?.rounds.length === 1 && !drawing()?.moreRounds ? drawing()?.rounds[0] : undefined)
  /** Nothing of it is done yet: its screens come one by one, and there is only them to look at. */
  const born = createMemo(() => !!drawing()?.drawing && firstRound()?.status === 'drawing')
  const quiet = () => born() && !aiming() && !writing() && !drafts().length
  /** Neither the notes nor the rounds are beside it, or under it on a phone. */
  const isBare = () => !!isPutAway() || quiet() || isLine()
  /** On a phone that lies down one writes in a line over the surface, which has all of the page then. */
  const isLine = () => isLying() && !!writing()
  const under = () => (isLine() ? 0 : ZOOM_ROOM.bottom)
  const bars = () => BAR + under() + (isBare() ? 0 : ROUNDS)
  /** Its screens in the order they were drawn. */
  const inOrder = createMemo((): readonly string[] => {
    const said = (firstRound()?.steps ?? []).map((s) => s.board).filter((of) => board(of))
    return [...said, ...boards().flatMap((b) => (said.includes(b.id) ? [] : [b.id]))]
  })
  /** The first drawing seen again: two steps for each screen, its lines and then its picture. */
  const [turn, setTurn] = createSignal<number | null>(null)
  const canWatch = () => firstRound()?.status === 'done' && boards().length > 0 && past() === null
  const watch = () => {
    stopNoting()
    setPlaying(null)
    select(null)
    all()
    setTurn(0)
  }
  createEffect(() => {
    const now = turn()
    if (now === null) return
    const steps = boards().length * 2
    const timer = setTimeout(() => setTurn(now < steps ? now + 1 : null), Math.min(STEP, WATCH / steps))
    onCleanup(() => clearTimeout(timer))
  })
  const again = (b: Board, now: number): Board => {
    const at = now - inOrder().indexOf(b.id) * 2
    if (at >= 2) return b
    const { files: _, ...bare } = b
    return { ...bare, state: at === 1 ? 'drawing' : 'planned', playable: false }
  }

  // ── What the surface shows ────────────────────────────────────────────────

  const changed = createMemo(() => new Map((round.value()?.boards ?? []).map((c) => [c.board, c] as const)))
  const lit = createMemo(() => {
    const found = finding.found()
    return found ? new Set(found.canvases.flatMap((c) => c.boards.map((b) => b.board))) : null
  })
  const surface = createMemo((): Board[] => {
    const old = past() === null ? null : before.value()
    if (old) {
      const then = new Set(old.boards.map((b) => b.id))
      return [
        ...old.boards.map((b) => onSurface(b)),
        // Not there yet: only where it is now.
        ...boards()
          .filter((b) => !then.has(b.id))
          .map((b) => ({ ...onSurface(b), state: 'planned' as const, playable: false })),
      ]
    }
    const words = lit()
    const now = turn()
    if (now !== null) return boards().map((b) => again(onSurface(b), now))
    return boards().map((b) => {
      const shown = onSurface(b)
      if (words && !words.has(b.id)) return { ...shown, state: 'planned' as const }
      const was = held() ? changed().get(b.id) : undefined
      return was ? asBefore(shown, was) : shown
    })
  })
  const labels = createMemo((): CanvasLabel[] => {
    const now = (past() === null ? null : before.value()) ?? drawing()
    return (now?.sections ?? []).flatMap((s) => {
      const from = nameZoom({ x: s.x, y: s.y, text: s.title }, now?.boards ?? [])
      if (from === null) return []
      return [{ id: `section ${s.id}`, x: s.x, y: s.y, text: s.title, role: 'heading' as const, minZoom: from }]
    })
  })
  const current = (): Note | undefined => (stage() === 'done' ? notes()[at()] : undefined)
  /** With a few notes all of them are pins; with many, the ones on the screens in view. */
  const near = createMemo((): ReadonlySet<string> | null => {
    if (notes().length + drafts().length + aside().length <= MANY || !region().w) return null
    return new Set(inView(boards(), region()).map((b) => b.id))
  })
  const pins = createMemo((): CanvasPin[] => {
    if (stage() === 'past' || held() || lit() || turn() !== null) return []
    const now = writing()
    const seen = near()
    const every = stage() === 'draft' ? drafts() : [...notes(), ...drafts()]
    const all = seen ? every.filter((note) => note.board !== null && seen.has(note.board)).slice(0, MOST_PINS) : every
    const on = all.flatMap((note): CanvasPin[] =>
      note.board === null || (now && now.note === note.id)
        ? []
        : [
            {
              id: note.id,
              board: note.board,
              x: note.x ?? CORNER.x,
              y: note.y ?? CORNER.y,
              ...(note.n ? { n: note.n } : {}),
              state: pinState(note),
              ...(note.state === 'asked' ? { hue: 'amber' as const } : {}),
              ...(current()?.id === note.id ? { active: true } : {}),
              a11y: `Note ${note.n}, ${noteWhere(note)}: ${note.words}`,
            },
          ],
    )
    for (const { key, writing, words } of aside().slice(-MANY)) {
      const { board, x, y } = writing.spot
      // The note it changes has a pin already, unless it was taken off.
      if (board === null || (seen && !seen.has(board)) || every.some((note) => note.id === writing.note)) continue
      on.push({ id: key, board, x: x ?? CORNER.x, y: y ?? CORNER.y, a11y: `Not finished: ${words.slice(0, 200)}` })
    }
    if (now && now.spot.board !== null) {
      const mine = drafts().find((note) => note.id === now.note)
      on.push({
        id: WRITING,
        board: now.spot.board,
        x: now.spot.x ?? CORNER.x,
        y: now.spot.y ?? CORNER.y,
        n: mine?.n ?? drafts().length + 1,
        active: true,
        a11y: 'The note you are writing',
      })
    }
    return on
  })
  /** The agent at work, on the screen it draws. */
  const cursor = createMemo((): CanvasCursor | null => {
    const now = turn()
    if (now === null && (stage() !== 'sent' || !drawing()?.drawing)) return null
    const on = now === null ? boards().find((b) => b.state === 'drawing') : board(inOrder()[(now - 1) / 2] ?? null)
    return on ? { board: on.id, label: agentName(drawing()?.head.agent ?? null).slice(0, 40) } : null
  })
  const live = createMemo((): CanvasPlaying | null => {
    const page = board(playing())?.page
    return page && past() === null ? { board: playing() as string, src: page } : null
  })

  /** What is about the place at x, over the surface at one of its ends, would lie on it. */
  const isUnder = (x: number, end: 'start' | 'end'): boolean => {
    const { w, zoom } = region()
    const at = (x - region().x) * zoom
    return (end === 'end' ? w * zoom - at : at) < overWidth() + OVER
  }
  /**
   * With the panel put away, or on a phone that lies down, one writes over the surface, which keeps its size and its
   * place then: where the panel would be, or at the other end when what is written about is there. It goes to that one
   * only when it has to.
   */
  const over = createMemo((was: 'start' | 'end' | null) => {
    const at = writing()?.spot
    if (!at || !(noSide() || isLine())) return null
    const [now, of] = [was ?? 'end', board(at.board)]
    if (!of || !region().w) return now
    const other = now === 'end' ? 'start' : 'end'
    const { x } = placeOf(at, of)
    return isUnder(x, now) && !isUnder(x, other) ? other : now
  }, null)

  /** The small map, unless it would lie on the screen that is picked, or on the only one in view. */
  const map = createMemo(() => {
    const wide = iii.env.windowClass === 'wide'
    const mine = board(writing()?.spot.board ?? selected() ?? current()?.board ?? null)
    const on = inView(boards(), region())
    const kept = mine ? [mine] : on.length === 1 ? on : []
    return over() !== 'start' && !kept.some((b) => mapCovers(boards(), region(), b, wide))
  })

  // ── Where it goes ─────────────────────────────────────────────────────────

  /** What is written about; the same one for as long as it is that place, also once it is a note. */
  const spot = createMemo(() => writing()?.spot ?? null)
  /** What was asked for the size the surface had, until something else is. */
  let fitted: { to: (box: Size) => CanvasView; box: Size; view: CanvasView; bare: boolean } | null = null
  /** The zoom that another surface goes on with, until it has it. */
  let goesOn: number | null = null
  /** When the surface was asked to go somewhere, and hasn't said yet that it is there. */
  let askedAt: number | null = null
  /** Where it was asked to go before that, and may still say that it is: it hears of the last one later. */
  let left: CanvasView[] = []
  /** The person moved it since. */
  let isMoved = false
  /** Another surface is there, and didn't say where yet. */
  let isNew = false
  /** The steps it was asked for, and didn't say yet that it took. */
  let steps = { by: 1, at: 0 }
  const send = (to: CanvasView) => {
    const at = Date.now()
    if ('by' in to) steps = { by: stepsLeft() * to.by, at }
    else steps = { by: 1, at }
    // What is there already says nothing more.
    askedAt = 'by' in to || restsAt(to, region(), boards()) ? null : at
    left.push(view() ?? { all: true })
    isMoved = false
    goesOn = null
    ask(to)
  }
  const stepsLeft = (): number => (Date.now() - steps.at < STEPPED ? steps.by : 1)
  const setView = (to: CanvasView) => {
    fitted = null
    send(to)
  }
  /** Goes to what `to` says for the surface's size, also when that turns out to be another. */
  const fit = (to: (box: Size) => CanvasView, box = room()) => {
    fitted = { to, box, view: to({ ...box, w: Math.max(box.w, NARROWEST) }), bare: isBare() }
    send(fitted.view)
  }
  /**
   * Whether the surface is where it was asked to be. What it says comes late, and in any order with the window's size:
   * where it was before it heard, or how what it holds is seen in a window that isn't laid out anew yet. Only once it
   * was there, or had the time to be, does another place say that the person moved it; and never one that it was asked
   * for before, however late: a slow phone says where it begins when it is on its way to what is new.
   */
  const hears = (was: Region, now: Region) => {
    isNew = false
    if (Math.abs(now.zoom / was.zoom - 1) > 0.001) steps = { by: 1, at: 0 }
    const to = view()
    if (!to || 'by' in to) return
    if (restsAt(to, now, boards())) {
      // A larger surface may have in sight again what the person moved away from.
      if (askedAt !== null || isSame(sizeOf(was), sizeOf(now))) isMoved = false
      askedAt = null
      left = []
    } else if (left.some((from) => restsAt(from, now, boards()))) return
    else if (askedAt === null || Date.now() - askedAt > LATE) isMoved = true
  }
  /**
   * Another surface takes the place of the one there was, as when a fold is closed. It knows nothing of that one: it
   * would go to what was asked for last, or a step from all of it. What was gone to is gone to again, for its size.
   * Where the person went on from there, what was in the middle stays in the middle, and as large.
   */
  const carryOn = () => {
    const [to, { x, y, w, h, zoom }] = [view(), region()]
    isNew = true
    if (!w) return
    const isThere = to && !('by' in to) && !isMoved
    if (isThere && !isLineOf(to)) return fitted ? fitNew() : send(to)
    // A line that it didn't reach yet is where it was going.
    const on = isThere && 'w' in to ? to : { x, y, w, h }
    const large = isThere ? (goesOn ?? (w * zoom) / on.w) : zoom * stepsLeft()
    setView(lineAt(on.x + on.w / 2, on.y + on.h / 2, newRoom().w / large))
    goesOn = large
  }
  const fitNew = () => {
    if (fitted) fit(fitted.to, newRoom())
  }
  // The window's size comes a moment after its class: the surface may be another one by then, for the size there was.
  createEffect(
    on(
      () => [iii.env.width, iii.env.height],
      () => {
        if (isNew) fitNew()
      },
      { defer: true },
    ),
  )
  /**
   * Once a line of the world is there, no view holds it: a surface that gets wider would make it larger, and what one
   * sees is as large as it was.
   */
  const letGo = (now: Region) => {
    const to = view()
    if (!to || !isLineOf(to) || !(goesOn || askedAt === null)) return
    setView({ by: (goesOn ?? now.zoom) / now.zoom })
  }
  /** The surface has all of the page by now, for the line one writes in. */
  let isLined = false
  /** How large it is with no keyboard over the page. */
  let whole: Size = { w: 0, h: 0 }
  const rested = (now: Region) => {
    const was = region()
    setRegion(now)
    hears(was, now)
    const [size, had, at] = [sizeOf(now), sizeOf(was), spot()]
    if (grows()) {
      // What goes while nobody writes is a notice's, or another window's.
      if (!at || Math.abs(size.w - whole.w) > 1 || size.h > whole.h) whole = size
      else if (size.h < whole.h - 1) keysTook(whole.h - size.h, whole.h + bars())
    }
    if (at && grows() && shown()) {
      const isFirst = isLine() && !isLined && (size.w !== had.w || size.h !== had.h)
      if (isFirst) isLined = true
      if (!was.w || isFirst) return toSpot(at)
      // The keyboard came, or a narrower window. Where the person moves it meanwhile, it stays.
      const to = size.w < had.w - 1 || size.h < had.h - 1 ? keepSpot(at, size.h) : null
      return to ? setView(to) : letGo(now)
    }
    if (!fitted) return letGo(now)
    const box = room()
    if (isSame(box, fitted.box)) return
    // Once the person moved it, it stays where they left it.
    if (isMoved) return
    // The panel that comes or goes makes what is seen smaller or larger, and never something else.
    if (fitted.bare !== isBare() && 'all' in fitted.view !== 'all' in fitted.to(box))
      fitted = { ...fitted, box, bare: isBare() }
    else fit(fitted.to)
  }
  const all = () => setView({ all: true })
  const goTo = (of: readonly string[], pad = 24) => {
    if (of.length) setView({ boards: [...of], pad })
  }
  /**
   * A screen as wide as the surface, with the place that is written about in its middle, or near it at the screen's
   * ends: there it is over the keyboard too, and as large. With no keyboard to come nothing is seen past the ends that
   * needn't be.
   */
  const closeTo = (of: BoardView, y: number) => {
    const { w, h } = region()
    const wide = of.w + 32
    const end = grows()
      ? (OFF_MIDDLE * wide) / (iii.env.width || 390)
      : Math.min(of.h + 48, w ? (wide * h) / w : Number.POSITIVE_INFINITY) / 2 - 24
    const middle = of.y + Math.max(end, Math.min(y * of.h, of.h - end))
    setView(lineAt(of.x + of.w / 2, middle, wide))
  }
  const room = (): Size => (region().w ? sizeOf(region()) : newRoom())
  /** The surface's size before the host says it: the window less the bar and what stands around the surface. */
  const newRoom = (): Size => {
    const { width, height, windowClass } = iii.env
    if (windowClass !== 'wide')
      return { w: width || 390, h: Math.max(320, (height || 800) - (isPutAway() ? BAR + ZOOM_ROOM.bottom : 300)) }
    return { w: (width || 1200) - (isBare() ? 0 : sideTakes()), h: (height || 844) - bars() }
  }
  /** The keyboard is open before one writes: it came with the words to find, or on the page before this one. */
  const isTaken = (now: Region) => keysAreOpen(sizeOf(now).h + bars())
  /** To what is written about: a phone has it close, over the field. Beside the notes it only comes into view, unless it is there. */
  const toSpot = (to: Spot) => {
    const [of, now] = [board(to.board), region()]
    if (of && compact()) return closeTo(of, to.y ?? CORNER.y)
    // What stands beside the surface goes first there, and no view makes it larger for that. Then this is asked again.
    if (isLying() && now.w && !isLined) return setView({ by: 1 })
    // What is behind the zoom is seen too.
    const seen = { ...now, h: now.h + under() / now.zoom }
    const isSeen = !of || inView([placeOf(to, of)], seen).length > 0
    if (!grows() || !now.w) return isSeen ? undefined : goTo([of.id], 40)
    const moved =
      isSeen && !keysTake() ? null : keepSpot(to, isTaken(now) ? now.h * now.zoom : whole.h - keysTake(), !isSeen)
    // Where nothing has to move, no view holds it any more: that one would be another size over the keyboard.
    setView(moved ?? { by: 1 })
  }
  /** What keeps it in the middle `high` dp, if anything has to. */
  const keepSpot = (at: Spot, high: number, begins = false): CanvasView | null => {
    const of = board(at.board)
    return of ? inSight(region(), of, placeOf(at, of), high, begins) : null
  }
  const boardsOf = (some: readonly Note[]): string[] => [...new Set(some.flatMap((n) => (n.board ? [n.board] : [])))]
  const compact = () => iii.env.windowClass !== 'wide'
  /** To what a round did: `ids` with the most wanted first. */
  const goToDone = (ids: readonly string[]) => {
    const done = [...new Set(ids)].flatMap((of) => board(of) ?? [])
    if (done.length) fit((box) => doneLook(boards(), done, box, compact()))
    return done.length > 0
  }
  /** The round whose answers were there when the person came for one screen: they don't take them to another. */
  let came: number | null = null
  /** At first: what is new, else the screens that something is said about, else the first ones. */
  const begin = (now: Drawing) => {
    const wanted = str(params.board)
    if (wanted && now.boards.some((b) => b.id === wanted)) {
      came = now.news?.round ?? null
      select(wanted)
      goTo([wanted])
      if (params.note === true) startNote()
      return
    }
    if (!now.boards.length) return
    // Which note is the first one is known once the round is read: then it is gone to.
    const done = now.rounds.find((r) => r.round === now.news?.round)
    if (done && goToDone(done.changed.flatMap((c) => (c.what === 'gone' ? [] : [c.board])))) return
    // Nothing to read yet: all of what is to come.
    if (born()) return all()
    const said = boardsOf([...now.drafts, ...(now.drawing?.notes ?? []), ...(now.waiting?.notes ?? [])])
    const on = said.flatMap((of) => board(of) ?? [])
    fit((box) => firstLook(now.boards, on, box, compact()))
  }
  createEffect(
    on(drawing, (now, was) => {
      if (now && !was) begin(now)
    }),
  )
  // More screens are planned while it is born: all of them are seen.
  createEffect(
    on(
      () => (born() ? boards().length : 0),
      (now, was) => {
        if (was && now > was && !(grows() && writing())) all()
      },
    ),
  )
  /** The answers that can be read now, whatever stands in their place for a while. */
  const told = createMemo(() => {
    const of = past() === null ? answered() : null
    return of !== null && round.value()?.round.round === of ? of : null
  })
  /** The one whose screens were gone to. */
  let wentTo: number | null = null
  // A round is done: to the screens it changed, unless the person is in the middle of something.
  createEffect(
    on([told, stage], ([done, now], was) => {
      if (done === null) wentTo = null
      if (done === null || now !== 'done' || playing()) return
      if (wentTo !== done) {
        wentTo = done
        if (came === done) {
          came = null
          return void setAt(
            Math.max(
              0,
              notes().findIndex((note) => note.board === selected()),
            ),
          )
        }
        setAt(0)
        // What was picked before says nothing of these.
        select(null)
        const did = [...changed().values()].flatMap((c) => (c.what === 'gone' ? [] : [c.board]))
        goToDone([...boardsOf(notes().slice(0, 1)), ...did])
      } else if (compact() && !isPutAway() && was?.[1] === 'draft') {
        // The answer that is read again has its screen above it.
        showNote(at())
      }
    }),
  )

  // ── Notes ─────────────────────────────────────────────────────────────────

  /** The next tap on a screen says where. */
  const startNote = () => {
    hold(false)
    setPast(null)
    setPlaying(null)
    setText('')
    aim(true)
    const on = picked()
    if (on && compact()) closeTo(on, 0.5)
  }
  /** About a whole screen, or a place of it once one is tapped. */
  const noteOn = (on: BoardView) => {
    startNote()
    write({ board: on.id, x: null, y: null })
  }
  const write = (spot: Spot) => {
    book.write(spot)
    if (spot.board) select(spot.board)
    // Beside the notes it was tapped where it is.
    if (compact()) toSpot(spot)
  }
  const change = (note: Note) => {
    if (note.state !== 'draft') return
    book.change(note)
    if (note.board) select(note.board)
  }
  /** Answers what the agent asked, at the place of the note it asked about. */
  const reply = (note: Note) => {
    answer(id, note)
    if (note.board) select(note.board)
    toSpot(note)
  }
  /** Goes on with words that wait. */
  const goOn = (one: Unfinished) => {
    book.goOn(one)
    const { spot } = one.writing
    if (!board(spot.board)) return
    select(spot.board)
    toSpot(spot)
  }
  const isThere = createMemo(() => !!drawing() && shown())
  /** The place that was gone to. */
  let went: Spot | null = null
  // On a touch screen the keyboard comes with the field, however it was begun: here, on another page or before the app
  // was closed. Another surface, as when a fold is closed, says anew where it is.
  createEffect(
    on([spot, isThere, compact], ([at, now, small], was) => {
      if (!at) {
        went = null
        // What comes back beside the surface makes nothing smaller either.
        if (isLined) setView({ by: 1 })
        isLined = false
      }
      if (!grows() || !at || !now) return
      const isOther = was !== undefined && was[2] !== small
      if (at === went && !isOther) return
      went = at
      if (isOther) setRegion({ ...region(), w: 0 })
      toSpot(at)
      const timer = setTimeout(() => isTaken(region()) || noKeys(), NO_KEYS)
      onCleanup(() => clearTimeout(timer))
    }),
  )
  /** For something else to be looked at: what is said in the field waits at its place. */
  const stopNoting = () => {
    aim(false)
    putAside()
  }
  /** The note key and Escape: no more pointing. A field with words in it stays open. */
  const stopPointing = () => {
    if (words().trim()) aim(false)
    else stopNoting()
  }
  /** Escape: the page that plays, else the pointing. */
  const onEscape = () => {
    if (playing()) setPlaying(null)
    else stopPointing()
  }
  /** The pointing ends as they go, not when they are known to have gone: that may be much later. */
  const sendAll = async () => {
    if (!drafts().length) return
    stopPointing()
    if (await book.sendAll()) looksGood()
  }

  // ── The rest ──────────────────────────────────────────────────────────────

  /** The person says that they read the answers. */
  function looksGood(): void {
    const said = news()
    setReopened(null)
    hold(false)
    if (!said) return
    setSeenHere(said.round)
    seen(id, said.round)
  }
  /** Another one is read: what is picked goes with it. */
  const readNote = (i: number) => {
    setAt(i)
    if (selected()) select(board(notes()[i]?.board ?? null)?.id ?? null)
  }
  /** The one after it, with the surface at its screen. */
  const showNote = (i: number) => {
    readNote(i)
    const of = notes()[i]?.board
    if (of && board(of)) goTo([of], 40)
  }
  const seePast = (n: number | null) => {
    stopNoting()
    setPlaying(null)
    setText('')
    setPast(n)
  }
  /** The answers of the last round once more, and away again. New ones stay: that they were read isn't said by this. */
  const seeAnswers = () => {
    const open = stage() === 'done'
    seePast(null)
    hold(false)
    if (!news() && isOver(newest())) setReopened(open ? null : (newest()?.round ?? null))
  }
  /** In its place on the surface; a phone has no room for that. */
  function play(of: string): void {
    if (!board(of)?.page) return
    if (compact()) return void playWhole(of)
    aim(false)
    select(of)
    setPlaying(of)
  }
  /** On a page of its own, at any width. It comes back with the screen a note is wanted on, or with nothing. */
  async function playWhole(of: string): Promise<void> {
    aim(false)
    setPlaying(null)
    const on = str(obj(await iii.nav.push('play', { id, board: of, over: true }))?.note)
    if (!on || !board(on)) return
    select(on)
    startNote()
  }
  const press = (of: string | null, x: number, y: number) => {
    if (playing() && playing() !== of) setPlaying(null)
    if (aiming() && stage() !== 'past') {
      if (of) write({ board: of, x: round3(x), y: round3(y) })
      return
    }
    if (writing() && of) return write({ board: of, x: round3(x), y: round3(y) })
    select(of)
  }
  const openPin = (pin: string) => {
    const i = notes().findIndex((n) => n.id === pin)
    if (stage() === 'done' && i >= 0) {
      // Its answer is read in the panel.
      if (isPutAway()) putAway(false)
      return readNote(i)
    }
    const draft = drafts().find((n) => n.id === pin)
    if (draft) return change(draft)
    const waits = aside().find((one) => one.key === pin)
    if (waits) goOn(waits)
  }
  const [copying, setCopying] = createSignal<'png' | 'html' | null>(null)
  const copyAs = async (as: 'png' | 'html', of = picked()) => {
    if (!of || copying()) return
    if (of.state !== 'ready') return toast(`${of.name} isn’t drawn yet`, 'info')
    setCopying(as)
    await copy(id, of, as)
    setCopying(null)
  }
  /** What can be done with one screen: held on a phone, a right click on a computer. */
  const menu = async (of: string | null) => {
    const on = board(of)
    if (!on || past() !== null || turn() !== null) return
    if (!aiming() && !writing()) select(on.id)
    const drawn = on.state === 'ready' && !on.trouble
    const here = atHome()
    const isHome = here?.canvas === id && here.board === on.id
    const items: [label: string, icon: string, act: () => unknown][] = [
      ...(on.page && drawn ? [['Play', 'circle-play', () => play(on.id)] as [string, string, () => unknown]] : []),
      ['Write a note', 'message-square-plus', () => noteOn(on)],
      ...(drawn
        ? ([
            ['Copy as PNG', 'image', () => copyAs('png', on)],
            ...(on.live ? [['Copy as HTML', 'code', () => copyAs('html', on)]] : []),
            ['Share the picture', 'share-2', () => share(id, on)],
          ] as [string, string, () => unknown][])
        : []),
      isHome
        ? ['Take it off Home', 'house', () => keepAtHome(null)]
        : ['Keep it on Home', 'house', () => keepOnHome(on)],
    ]
    const choice = await iii.ui.actionMenu(null, {
      title: on.name,
      subtitle: `${on.w} × ${on.h}`,
      actions: items.map(([label, icon]) => ({ label, icon })),
    })
    await items[choice]?.[2]()
  }
  /** Said once, until it is answered: a kept screen shows only where its widget is, and adding that is up to the person. */
  const [keptFirst, setKeptFirst] = createSignal<string | null>(null)
  const keepOnHome = async (on: BoardView) => {
    keepAtHome({ canvas: id, board: on.id, title: on.title })
    if (await kept(TOLD)) toast(`${on.name} is kept on Home`)
    else setKeptFirst(on.name)
  }
  const gotIt = () => {
    setKeptFirst(null)
    void keep(TOLD, true)
  }
  const link = (href: string) => {
    const to = board(playing())?.links.find((l) => l.href === href)?.board
    if (!to) return toast('That goes to no screen of this canvas', 'info')
    goTo([to])
    if (board(to)?.page) play(to)
    else select(to)
  }
  /** Without the words, all the screens are there again. */
  const findNext = () => {
    const found = [...(lit() ?? [])]
    if (!found.length) return
    const to = found[(found.indexOf(selected() ?? '') + 1) % found.length]
    select(to)
    goTo([to])
  }
  const openRound = (n: number, of?: string) => {
    void iii.nav.push('round', { id, round: n, ...(of ? { board: of } : {}) })
  }

  return {
    id,
    drawing,
    error,
    gone,
    reload,
    stage,
    boards,
    board,
    picked,
    selected,
    select,
    news,
    answered,
    newest,
    asking,
    asked,
    questions,
    underWay,
    round,
    drafts,
    notes,
    current,
    at,
    showNote,
    last,
    next,
    roundOf,
    past,
    seePast,
    seeAnswers,
    pastError: before.error,
    pastReady: () => before.value() !== null,
    retryPast: before.retry,
    held,
    hold,
    surface,
    labels,
    pins,
    map,
    cursor,
    live,
    view,
    setView,
    carryOn,
    region,
    rested,
    all,
    goTo,
    aiming,
    aim,
    startNote,
    stopNoting,
    stopPointing,
    onEscape,
    aside,
    goOn,
    writing,
    spot,
    write,
    words,
    setWords,
    change,
    reply,
    cancel,
    /** Still pointing once it is kept: the next one is a tap away. */
    save: book.save,
    sendAll,
    saving: book.saving,
    sending: book.sending,
    remove: book.remove,
    leaving: book.leaving,
    looksGood,
    born,
    quiet,
    isBare,
    isLine,
    over,
    canWatch,
    watching: () => turn() !== null,
    watch,
    playing,
    play,
    playWhole,
    stopPlaying: () => setPlaying(null),
    press,
    openPin,
    link,
    copying,
    copyAs,
    menu,
    text,
    setText,
    looking,
    setLooking,
    finding,
    findNext,
    openRound,
    keptFirst,
    gotIt,
    openRounds: () => void iii.nav.push('rounds', { id }),
    openCanvas: () => open(id),
  }
}

/** What the surface has free, in dp. */
const sizeOf = ({ w, h, zoom }: Region): Size => ({ w: w * zoom, h: h * zoom })
const isSame = (a: Size, b: Size): boolean => Math.abs(a.w - b.w) < 1 && Math.abs(a.h - b.h) < 1

/** The place itself, on the surface. */
const placeOf = ({ x, y }: Spot, of: BoardView) => ({
  x: of.x + (x ?? CORNER.x) * of.w,
  y: of.y + (y ?? CORNER.y) * of.h,
  w: 0,
  h: 0,
})

const round3 = (n: number): number => Math.round(n * 1000) / 1000

/** A screen as the surface takes it. */
function onSurface(b: BoardView): Board {
  return {
    id: b.id,
    x: b.x,
    y: b.y,
    w: b.w,
    h: b.h,
    title: b.trouble ? `${b.title}, can’t be shown` : b.title,
    playable: b.live && b.page !== null && b.state === 'ready',
    state: b.state,
    files: b.files,
  }
}

/** The same screen before the round: its old picture, or only its outline when it wasn't there. */
const asBefore = (b: Board, was: Changed): Board =>
  was.before ? { ...b, files: was.before.files, playable: false } : { ...b, state: 'planned', playable: false }
