/**
 * From T3 Code (apps/web/src/components/sidebar/sidebarRowLayout.ts, and the
 * parts of apps/web/src/components/sidebar/SidebarThreadRow.tsx that decide
 * which line of a row holds what and how tall it is, at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the lines are worked out here, from what a row has to show
 * and not from what it drew, so the windowed list knows a row's height before
 * the row exists. No outline rows. A draft is as tall as a chat with nothing
 * extra, where T3 Code gives it room for every item: empty lines fold here, so
 * most cards have two and a draft with three had an empty one. Not every chat
 * has a project here, so a card can have nothing but its time to show above
 * the title: its harness goes there (`cardLayout`), and without one the title
 * (`cardVariant`).
 */
import {
  offeredSidebarRowLayout,
  resolveSidebarRowLines,
  type SidebarRowItemId,
  type SidebarRowLayout,
  type SidebarRowToken,
  type SidebarRowVisibleLine,
} from '@/lib/sidebar-row-layout'

/**
 * "slim" is a filed row's one line; "folder" is a one-line row inside a project
 * section; "folder-multiline" adds the card's top and bottom line items under it,
 * and is the form of a card that would have a blank top line.
 */
export type SidebarThreadRowVariant =
  | 'card'
  | 'slim'
  | 'folder'
  | 'folder-multiline'

/** The items of the layout this thread has something for. */
export type SidebarRowContent = ReadonlySet<SidebarRowItemId>

const VISIBLE_LINES = ['top', 'middle', 'bottom'] as const

const SHARED_TEXT_CLASS_NAME = 'min-w-0 max-w-max basis-0 grow-[100]'

/**
 * Text items split a crowded line evenly and give back what they don't need, so a short one
 * keeps its full width beside a long project name. Spacers get only what the text leaves over.
 */
export function sidebarRowItemFlexClassName(
  token: Pick<SidebarRowToken, 'id' | 'form'>,
  titleStretches: boolean,
) {
  switch (token.id) {
    case 'spacer':
      return 'min-w-0 flex-1'
    case 'title':
      // A crowded line still leaves the title a few characters.
      return titleStretches
        ? 'min-w-12 basis-0 grow-[100]'
        : 'min-w-12 max-w-max basis-0 grow-[100]'
    case 'projectName':
      return SHARED_TEXT_CLASS_NAME
    case 'environment':
      return token.form === 'compact' ? 'shrink-0' : SHARED_TEXT_CLASS_NAME
    case 'agents':
      return namesHarness(token) ? SHARED_TEXT_CLASS_NAME : 'shrink-0'
    default:
      return 'shrink-0'
  }
}

/** Lines joined into one keep a spacer only where it separates two items. */
function withoutStraySpacers(tokens: ReadonlyArray<SidebarRowToken>) {
  return tokens.filter(
    (token, index) =>
      token.id !== 'spacer' ||
      (index > 0 &&
        index < tokens.length - 1 &&
        tokens[index - 1]?.id !== 'spacer' &&
        tokens.slice(index + 1).some((next) => next.id !== 'spacer')),
  )
}

const withoutFolderItems = (tokens: ReadonlyArray<SidebarRowToken>) =>
  tokens.filter(
    // Folder rows show the time in their own slot.
    (token) =>
      token.id !== 'projectIcon' &&
      token.id !== 'projectName' &&
      token.id !== 'title' &&
      token.id !== 'time',
  )

/** A card's height in rem, from the lines it shows; summed in px at the 16px default. */
export function sidebarCardHeightRem(input: {
  middleFolds: boolean
  bottomFolds: boolean
  titleLine: SidebarRowVisibleLine
  reservesWrappedTitle: boolean
}): number {
  return (
    (16 +
      20 +
      (input.middleFolds ? 0 : 24) +
      (input.bottomFolds ? 0 : input.titleLine === 'bottom' ? 22 : 18) +
      (input.reservesWrappedTitle ? 20 : 0)) /
    16
  )
}

export interface SidebarRowShape {
  readonly lines: Record<
    SidebarRowVisibleLine,
    ReadonlyArray<SidebarRowToken> | null
  >
  readonly titleLine: SidebarRowVisibleLine
  /** A spacer on the title's line takes the free space, so the title keeps its natural width. */
  readonly titleStretches: boolean
  readonly titleWraps: boolean
  /** Under Fit, a wrapped title takes a second line only when it needs one. */
  readonly titleGrows: boolean
  /** The row's own height in px at the 16px default; one line short when the title grows. */
  readonly height: number
}

/** The space above and below a card. */
export const CARD_GAP_PX = 4

function rowHeight(
  variant: SidebarThreadRowVariant,
  cardHeightRem: number,
  hasMetaLine: boolean,
  touch: boolean,
): number {
  if (variant === 'card') return cardHeightRem * 16 + CARD_GAP_PX
  if (variant === 'folder-multiline' && hasMetaLine) return 54
  return touch ? 44 : 36
}

/** The harness by name, beside its mark: only `cardLayout` puts it on a row. */
const HARNESS_NAME: SidebarRowToken = {
  id: 'agents',
  form: 'wide',
  key: 'agents-name',
}

export const namesHarness = (token: Pick<SidebarRowToken, 'id' | 'form'>) =>
  token.id === HARNESS_NAME.id && token.form === HARNESS_NAME.form

/** What a card's top line has left of the time that ends it. */
const besideTime = (layout: SidebarRowLayout) =>
  layout.top.at(-1)?.id === 'time' ? layout.top.slice(0, -1) : layout.top

const shows = (
  tokens: ReadonlyArray<SidebarRowToken>,
  content: SidebarRowContent,
) => tokens.some(({ id }) => id !== 'spacer' && content.has(id))

/**
 * The layout as a card of this chat uses it. Where nothing would stand beside
 * the time, the harness comes up from its own line, mark and name, in the place
 * and the look of a project's. Not for somebody who hid it.
 */
export function cardLayout(
  layout: SidebarRowLayout,
  content: SidebarRowContent,
): SidebarRowLayout {
  const mark = VISIBLE_LINES.flatMap((line) => layout[line]).find(
    ({ id }) => id === 'agents',
  )
  if (!mark || !content.has('agents') || shows(besideTime(layout), content))
    return layout
  const without = (line: SidebarRowVisibleLine) => {
    const tokens = layout[line]
    // A line kept for its height is kept without its one item as well.
    const keepsPlace =
      layout.keepLines.length > 0 && !tokens.some(({ id }) => id === 'title')
    return tokens.flatMap((token) =>
      token !== mark
        ? [token]
        : keepsPlace
          ? [{ id: 'spacer', form: null, key: 'agents-place' } as const]
          : [],
    )
  }
  return {
    ...layout,
    top: [mark, HARNESS_NAME, ...without('top')],
    middle: without('middle'),
    bottom: without('bottom'),
  }
}

/**
 * The form of a chat that no project's header stands over. A card, unless
 * nothing would stand beside the time on its top line: then the title does. A
 * project the layout has elsewhere still needs the card, whose lines alone name
 * it, and so does a layout that wants every card equally tall.
 */
export function cardVariant(
  layout: SidebarRowLayout,
  content: SidebarRowContent,
): 'card' | 'folder-multiline' {
  const needsCard =
    layout.keepLines.length > 0 ||
    shows(besideTime(layout), content) ||
    VISIBLE_LINES.some((line) =>
      layout[line].some(
        ({ id }) =>
          (id === 'projectIcon' || id === 'projectName') && content.has(id),
      ),
    )
  return needsCard ? 'card' : 'folder-multiline'
}

/** What each line of a row holds, and how tall that makes it. */
export function resolveSidebarRowShape(input: {
  readonly variant: SidebarThreadRowVariant
  readonly layout: SidebarRowLayout
  readonly content: SidebarRowContent
  /** One-line rows are finger-sized. */
  readonly touch?: boolean
}): SidebarRowShape {
  const { variant, content } = input
  // An item nobody can see or move keeps no line: it would stand there blank.
  const layout = offeredSidebarRowLayout(input.layout)
  const onTitleLine = (check: (line: SidebarRowVisibleLine) => boolean) =>
    VISIBLE_LINES.some(
      (line) =>
        layout[line].some((token) => token.id === 'title') && check(line),
    )
  const titleLine =
    VISIBLE_LINES.find((line) =>
      layout[line].some((token) => token.id === 'title'),
    ) ?? 'middle'
  const titleStretches =
    variant !== 'card' ||
    !onTitleLine((line) => layout[line].some((token) => token.id === 'spacer'))
  // Cards can let a long title wrap onto a second line; slim and folder rows stay one line.
  const titleWraps =
    variant === 'card' &&
    onTitleLine((line) =>
      layout[line].some(
        (token) => token.id === 'title' && token.form === 'wrap',
      ),
    )
  // Same height reserves the second line, and so does the top line, where hover controls narrow
  // the title and would make it rewrap.
  const titleGrows =
    titleWraps && titleLine !== 'top' && layout.keepLines.length === 0

  const hasContent = (token: SidebarRowToken) => content.has(token.id)
  // Folder rows sit under a heading and draw the title themselves: the title's line keeps its
  // other items, and every other line joins one line under it.
  const lines =
    variant === 'card'
      ? resolveSidebarRowLines({
          lines: layout,
          titleLine,
          keepLines: layout.keepLines,
          hasContent,
        })
      : variant === 'folder-multiline'
        ? resolveSidebarRowLines({
            lines: {
              top: [],
              middle: withoutFolderItems(layout[titleLine]),
              bottom: withoutStraySpacers(
                VISIBLE_LINES.filter((line) => line !== titleLine).flatMap(
                  (line) => withoutFolderItems(layout[line]),
                ),
              ),
            },
            titleLine: 'middle',
            // The merged line keeps whenever any of the card's lines is kept.
            keepLines: layout.keepLines.length > 0 ? ['bottom'] : [],
            hasContent,
          })
        : { top: null, middle: null, bottom: null }

  return {
    lines,
    titleLine,
    titleStretches,
    titleWraps,
    titleGrows,
    height: rowHeight(
      variant,
      sidebarCardHeightRem({
        middleFolds: lines.middle === null,
        bottomFolds: lines.bottom === null,
        titleLine,
        reservesWrappedTitle: titleWraps && !titleGrows,
      }),
      lines.bottom !== null,
      input.touch ?? false,
    ),
  }
}

/** What every chat has something for, whatever it is or does. */
const PLAIN_CONTENT: SidebarRowContent = new Set(['title', 'time', 'spacer'])

/**
 * A draft's height in px at the 16px default, its gap included: as tall as a
 * chat with nothing extra, so also as tall as every card where the layout keeps
 * its lines, but never shorter than the draft's own two lines (header and
 * preview).
 */
export function draftCardHeight(
  layout: SidebarRowLayout,
  options: { compact: boolean; touch: boolean },
): number {
  const { height } = resolveSidebarRowShape({
    variant: options.compact ? 'folder' : 'card',
    layout,
    content: PLAIN_CONTENT,
    touch: options.touch,
  })
  return options.compact ? height : Math.max(height, 60 + CARD_GAP_PX)
}
