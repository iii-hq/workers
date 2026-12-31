import { type CSSProperties, useMemo, useSyncExternalStore } from 'react'
import { Button } from '@/components/shadcn/button'
import { usePart } from '@/hooks/use-part-choices'
import {
  followStyleEverywhere,
  partsOnTheirOwn,
  styleKind,
  subscribeFollowers,
} from '@/lib/style/style-kind'
import type { Style } from '@/lib/style/styles'
import { styleTokens } from '@/lib/style/values'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'
import { LookCards } from './LookCards'

/** Three rows in a frame, in a third of their size, from the values alone: a
 *  style brings no picture of its own. What it doesn't say is as iii has it:
 *  the page's own tokens may be those of the style that is on. */
function Preview({ style }: { style: Style }) {
  const tokens = useMemo(
    () => styleTokens(style.values ?? {}, { faint: true }),
    [style],
  )
  const or = (token: string, own: string) => tokens.get(token) ?? own
  return (
    <span
      aria-hidden
      className="flex h-16 w-full items-center overflow-hidden rounded-md bg-background p-2"
      style={
        {
          '--color-card-edge': or('--color-card-edge', 'var(--border)'),
          '--color-row-line': or('--color-row-line', 'var(--border)'),
          '--color-selected': or(
            '--color-selected',
            'var(--color-surface-selected)',
          ),
          '--row-ink': or('--row-ink', 'var(--foreground)'),
          '--selected-ink': or('--selected-ink', 'var(--foreground)'),
          '--selected-weight': or('--selected-weight', '400'),
          '--spacing-row-lg': or('--spacing-row-lg', '2.25rem'),
          '--spacing-group-gap': or('--spacing-group-gap', '0.25rem'),
        } as CSSProperties
      }
    >
      <span className="flex w-full flex-col rounded-sm border border-(--color-card-edge) p-1">
        <Line width="w-1/2" />
        <Line width="w-2/3" chosen />
        <span className="my-[calc(var(--spacing-group-gap)/4)] h-px bg-(--color-row-line)" />
        <Line width="w-2/5" />
      </span>
    </span>
  )
}

function Line({ width, chosen }: { width: string; chosen?: boolean }) {
  return (
    <span
      className={
        chosen
          ? 'flex h-[calc(var(--spacing-row-lg)/3)] items-center rounded-xs bg-(--color-selected) px-1'
          : 'flex h-[calc(var(--spacing-row-lg)/3)] items-center px-1'
      }
    >
      <span
        className={`${width} rounded-full ${
          chosen
            ? 'h-[calc(var(--selected-weight)*0.0125px-2.5px)] bg-(--selected-ink)'
            : 'h-0.5 bg-(--row-ink)'
        }`}
      />
    </span>
  )
}

const named = () =>
  partsOnTheirOwn()
    .map(({ name }) => name)
    .join('\n')

/** One style for everything, and what doesn't follow it. */
export function StyleRow() {
  const { offers, asked, wanted } = usePart(styleKind)
  const onTheirOwn = useSyncExternalStore(subscribeFollowers, named, named)
    .split('\n')
    .filter(Boolean)
  const looks = offers.map(({ key, title, path, style }) => ({
    key,
    title,
    note: path ? `from ${path.split('/')[0]}` : undefined,
    preview: <Preview style={style} />,
  }))
  const now = offers.find(({ key }) => key === wanted)
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.style}
      label="Style"
      description={
        asked === wanted
          ? now?.description
          : `${asked} isn’t running. ${now?.title} is shown until it is back.`
      }
      layout="stacked"
      control={
        <LookCards
          label="Style"
          looks={looks}
          at={looks.findIndex(({ key }) => key === wanted)}
          onChoose={(index) => styleKind.choose(looks[index].key)}
        >
          {onTheirOwn.length > 0 ? (
            <p className="col-span-full flex flex-wrap items-center gap-x-2 text-sm text-ink-faint">
              You chose the {inWords(onTheirOwn)} yourself, so{' '}
              {onTheirOwn.length > 1 ? 'they stay' : 'it stays'}.
              <Button variant="link" size="xs" onClick={followStyleEverywhere}>
                Use the style there, too
              </Button>
            </p>
          ) : null}
        </LookCards>
      }
    />
  )
}

const inWords = (names: string[]): string =>
  names.length < 2
    ? names.join('')
    : `${names.slice(0, -1).join(', ')} and the ${names.at(-1)}`
