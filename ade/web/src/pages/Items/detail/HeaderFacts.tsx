// From T3 Code (MIT), see ade/NOTICE.
import { ArrowLeft, FileDiff } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { Hint } from '../list/hint'
import {
  ConflictGlyph,
  MetaLine,
  PersonLabel,
  PrivateMark,
  SizeStat,
  stateLook,
} from '../list/presentation'
import type { Item } from '../types'
import { Ago } from './Ago'
import { CopyName } from './CopyName'

const COUNT = new Intl.NumberFormat('en-US')

/** Title, state, people and branches, under the crumbs. */
export function HeaderFacts({ item, title }: { item: Item; title: ReactNode }) {
  const { branch, size, stack } = item
  const { Icon, label, tone } = stateLook(item)
  return (
    <div className="min-w-0 space-y-2 px-4 pt-1 pb-3">
      {title}
      <MetaLine className="flex-wrap gap-y-1 text-xs text-ink-faint">
        <span className={`inline-flex items-center gap-1 font-medium ${tone}`}>
          <Icon aria-hidden className="size-4" />
          {label}
        </span>
        <PersonLabel person={item.author} />
        <span>
          opened <Ago at={item.created_at} />
        </span>
        <span>
          updated <Ago at={item.updated_at} />
        </span>
        {stack?.position ? (
          <Hint label="Its place in a stack of pull requests">
            {stack.position}/{stack.size}
          </Hint>
        ) : null}
        {item.private ? <PrivateMark /> : null}
      </MetaLine>
      {branch ? (
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-xs text-ink-faint">
          <span className="flex min-w-0 flex-1 basis-60 items-center gap-1">
            <CopyName
              value={branch.base}
              label="Copy the base branch"
              className="max-w-2/5 shrink-0"
            />
            <ArrowLeft
              role="img"
              aria-label="receives changes from"
              className="size-4 shrink-0"
            />
            <CopyName value={branch.head} label="Copy the branch" />
            <ConflictGlyph item={item} className="size-4" />
          </span>
          {size ? (
            <span className="ml-auto inline-flex shrink-0 items-center gap-2 tabular-nums">
              <span className="inline-flex items-center gap-1">
                <FileDiff aria-hidden className="size-4" />
                {COUNT.format(size.files)} {size.files === 1 ? 'file' : 'files'}
              </span>
              <SizeStat size={size} />
            </span>
          ) : null}
        </div>
      ) : null}
    </div>
  )
}
