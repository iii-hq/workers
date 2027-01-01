import {
  deviceWantsMoreContrast,
  drawnContrast,
  FORCED_COLORS_QUERY,
  readAppearance,
} from '../appearance-prefs'
import { changeColorsAtOnce } from '../at-once'
import { chatLists } from '../chat-parts'
import { partEntries } from '../part-entries'
import {
  createPartKind,
  type PartKind,
  type PartOffer,
} from '../parts/part-kind'
import { colorKinds } from '../theme/colors'
import {
  BUILT_IN_STYLES,
  OWN_STYLE,
  type Style,
  type StyledPart,
} from './styles'
import { putStyleTokens, styleTokens } from './values'

export interface OfferedStyle extends PartOffer {
  style: Style
}

/** Which style the person chose. It is chosen and kept as the look of any part
 *  is; what it says about the parts, they follow. */
export const styleKind = createPartKind<OfferedStyle>({
  entry: partEntries.style,
  standard: OWN_STYLE,
  plain: true,
})
for (const style of BUILT_IN_STYLES) {
  const { key, title, description } = style
  styleKind.offer({ key, title, description, style })
}

export function chosenStyle(): Style | undefined {
  const { offers, wanted } = styleKind.view()
  return offers.find((offer) => offer.key === wanted)?.style
}

/** Every part that follows a style, by the name Settings has for it. */
interface Follower {
  name: string
  kind: PartKind
  wants: (style: Style) => string | undefined
}
const partKindOf: Record<StyledPart, { name: string; kind: PartKind }> = {
  'chat-list': { name: 'chat list', kind: chatLists },
}
const FOLLOWERS: readonly Follower[] = [
  {
    name: 'light theme',
    kind: colorKinds.light,
    wants: (style) => style.colors?.light,
  },
  {
    name: 'dark theme',
    kind: colorKinds.dark,
    wants: (style) => style.colors?.dark,
  },
  ...Object.entries(partKindOf).map(([part, { name, kind }]) => ({
    name,
    kind,
    wants: (style: Style) => style.parts?.[part as StyledPart],
  })),
]

function pass(): void {
  const style = chosenStyle()
  for (const { kind, wants } of FOLLOWERS)
    kind.followStyle((style && wants(style)) ?? null)
}
pass()
styleKind.subscribe(pass)

/** The parts that keep a look the person chose for them alone, though the
 *  style has another one. */
export function partsOnTheirOwn(): readonly Follower[] {
  return FOLLOWERS.filter(({ kind }) => {
    const { choice, fromStyle } = kind.view()
    return choice !== null && fromStyle !== null && choice !== fromStyle
  })
}

/** Every one of them follows the style again. */
export function followStyleEverywhere(): void {
  for (const { kind } of partsOnTheirOwn()) kind.choose(null)
}

/** For a component that shows `partsOnTheirOwn`. */
export function subscribeFollowers(listener: () => void): () => void {
  const offs = FOLLOWERS.map(({ kind }) => kind.subscribe(listener))
  return () => {
    for (const off of offs) off()
  }
}

/** What is on the page. Drawing it again would stop every fade there. */
let painted = '[]'

/** Draws the values of the chosen style. Whoever asks for more contrast, or
 *  for colours of their own, keeps every edge and every mark. */
export function repaintStyle(): void {
  const contrast = drawnContrast(readAppearance(), deviceWantsMoreContrast())
  const forced = window.matchMedia?.(FORCED_COLORS_QUERY).matches ?? false
  const tokens = styleTokens(chosenStyle()?.values ?? {}, {
    faint: contrast !== 'more' && !forced,
  })
  const next = JSON.stringify([...tokens])
  if (next === painted) return
  painted = next
  changeColorsAtOnce(() => putStyleTokens(tokens))
}
