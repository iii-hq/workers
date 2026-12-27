import { type ReactNode, useEffect, useState } from 'react'
import { HarnessMark } from '@/components/chat/HarnessMark'
import { Button } from '@/components/shadcn/button'
import * as W from '@/lib/agent-registry-words'
import { formatMegabytes } from '@/lib/attachments/from-files'
import {
  type Install,
  installAgent,
  type RegistryPage,
  type RegistryProgram,
  registryPage,
} from '@/lib/backend/acp-registry'
import { errText } from '@/lib/errors'
import { Actions, Scrolled, Waiting } from './parts'

/** What the person opened: from the list, or an installed agent's update. */
export interface Opened {
  id: string
  name: string
  /** It comes from npm, as far as that is known before its page. */
  npm: boolean
  /** The version chats use now. */
  now: string | null
  /** The person wants that version once more. */
  again?: boolean
  /**
   * What the window shows of it. The page asks the publisher or npm, so only
   * the person leads there.
   */
  view: 'page' | 'install' | 'use'
}

/**
 * Everything that would come with an agent, and from where, before anything
 * is downloaded. The yes is to exactly this: it names the page's fingerprint,
 * and the worker refuses when the page would be another one by then.
 */
export function AgentPage({
  opened,
  onInstall,
  onBack,
}: {
  opened: Opened
  onInstall: (install: Install) => void
  /** To the list; none for an update. */
  onBack?: () => void
}) {
  const [page, setPage] = useState<RegistryPage | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [again, setAgain] = useState(0)

  // biome-ignore lint/correctness/useExhaustiveDependencies: `again` asks once more
  useEffect(() => {
    let over = false
    setPage(null)
    setError(null)
    registryPage(opened.id).then(
      (answer) => !over && setPage(answer),
      (failure) => !over && setError(errText(failure)),
    )
    return () => {
      over = true
    }
  }, [opened.id, again])

  const install = async (page: RegistryPage) => {
    setBusy(true)
    setError(null)
    try {
      onInstall(await installAgent(page.id, page.fingerprint))
    } catch (failure) {
      setError(errText(failure))
      setBusy(false)
    }
  }

  const back = onBack ? (
    <Button type="button" variant="outline" onClick={onBack} disabled={busy}>
      Back
    </Button>
  ) : null
  if (!page) {
    return (
      <>
        <Scrolled label={opened.name}>
          {error ? (
            <p role="alert" className="text-sm text-alert">
              {error}
            </p>
          ) : (
            <Waiting>{W.looking(opened.npm)}</Waiting>
          )}
        </Scrolled>
        <Actions>
          {back}
          {error ? (
            <Button type="button" onClick={() => setAgain((n) => n + 1)}>
              Try again
            </Button>
          ) : null}
        </Actions>
      </>
    )
  }
  return (
    <>
      {/* On a screen too low for both, a phone held sideways, the notes come
          first and scroll with the facts. */}
      <div className="flex min-h-0 flex-1 flex-col [@media(max-height:32rem)]:overflow-y-auto [@media(max-height:32rem)]:[&>section]:flex-none [@media(max-height:32rem)]:[&>section]:overflow-visible">
        <Scrolled label={`What ${page.name} brings`}>
          <div className="flex items-start gap-3">
            <HarnessMark harness={page} className="mt-0.5 size-8 shrink-0" />
            <div className="min-w-0">
              <p className="text-sm font-medium text-ink">
                {page.name}{' '}
                <span className="font-normal text-ink-faint tabular-nums">
                  {opened.now && opened.now !== page.version
                    ? `${opened.now} → ${page.version}`
                    : page.version}
                </span>
              </p>
              {page.description ? (
                <p className="text-pretty text-sm text-ink-faint">
                  {page.description}
                </p>
              ) : null}
            </div>
          </div>
          <dl className="mt-4 divide-y divide-border border-y border-border">
            <Fact label="Published by">
              {page.authors.join(', ') || 'The registry doesn’t say'}
            </Fact>
            {page.program ? (
              <ProgramFacts program={page.program} computer={page.computer} />
            ) : null}
            {page.license ? <Fact label="License">{page.license}</Fact> : null}
            {page.website || page.repository ? (
              <Fact label="More about it">
                <Links urls={[page.website, page.repository]} />
              </Fact>
            ) : null}
          </dl>
        </Scrolled>
        <div className="flex flex-col gap-2 border-t border-border px-5 pt-3 [@media(max-height:32rem)]:order-first [@media(max-height:32rem)]:border-t-0 [@media(max-height:32rem)]:pb-4">
          {page.refusal ? (
            <p className="text-sm text-warn">{page.refusal}</p>
          ) : (
            page.notes.map((note) => (
              <p key={note} className="text-pretty text-sm text-ink">
                {note}
              </p>
            ))
          )}
          {error ? (
            <p role="alert" className="text-sm text-alert">
              {error}
            </p>
          ) : busy ? (
            <p role="status" className="text-sm text-ink-faint">
              {W.looksAgain(opened.npm)}
            </p>
          ) : null}
        </div>
      </div>
      <Actions ruled={false}>
        {back}
        {error ? (
          // What was shown may be another page by now.
          <Button type="button" onClick={() => setAgain((n) => n + 1)}>
            Look again
          </Button>
        ) : page.refusal ? null : (
          <Button
            type="button"
            disabled={busy}
            focusableWhenDisabled
            data-agent-confirm={W.installs(
              page.name,
              page.version,
              page.program?.address,
            )}
            onClick={() => void install(page)}
          >
            {W.installLabel(page.version, opened.now)}
          </Button>
        )}
      </Actions>
    </>
  )
}

function ProgramFacts({
  program,
  computer,
}: {
  program: RegistryProgram
  computer: string | null
}) {
  const { npm } = program
  // A download's last address without its query, which the worker cut.
  const leads = program.endsAt !== program.address.split(/[?#]/)[0]
  return (
    <>
      <Fact label="Comes from" code>
        {program.address}
      </Fact>
      {program.endsAt && leads ? (
        <Fact label="Which leads to" code>
          {program.endsAt}
        </Fact>
      ) : null}
      {npm ? (
        <Fact label="Brings">{W.packages(npm.packages)}</Fact>
      ) : (
        <Fact label="Size">
          {program.size === null
            ? W.UNKNOWN_SIZE
            : formatMegabytes(program.size)}
        </Fact>
      )}
      {npm ? (
        <Fact label="List of packages" code>
          {npm.list}
        </Fact>
      ) : program.sha256 ? (
        <Fact label="Checksum" code>
          {program.sha256}
        </Fact>
      ) : null}
      <Fact label={computer ? `Goes to, on ${computer}` : 'Goes to'} code>
        {program.folder}
      </Fact>
      {program.command.length > 0 ? (
        <Fact label="iii starts" code>
          {program.command.map(quoted).join(' ')}
        </Fact>
      ) : (
        <Fact label="iii starts">A program of iii’s own, with Node.js</Fact>
      )}
      {program.env.length > 0 ? (
        <Fact label="With" code>
          {program.env.map(([name, value]) => (
            <span key={name} className="block">
              {name}={value}
            </span>
          ))}
        </Fact>
      ) : null}
    </>
  )
}

/** One argument stays one: a person reads where it begins and ends. */
function quoted(word: string): string {
  return /^[\w@%+=:,./-]+$/.test(word) ? word : JSON.stringify(word)
}

function Fact({
  label,
  code = false,
  children,
}: {
  label: string
  code?: boolean
  children: ReactNode
}) {
  return (
    <div className="grid grid-cols-1 gap-x-4 py-2 @md:grid-cols-[9rem_minmax(0,1fr)]">
      <dt className="text-sm text-ink-faint">{label}</dt>
      <dd
        className={
          code
            ? 'font-mono text-meta leading-5 text-ink [overflow-wrap:anywhere]'
            : 'text-sm text-ink [overflow-wrap:anywhere]'
        }
      >
        {children}
      </dd>
    </div>
  )
}

function Links({ urls }: { urls: (URL | null)[] }) {
  const hrefs = new Set(urls.flatMap((url) => (url ? [url.href] : [])))
  return [...hrefs].map((href) => (
    <a
      key={href}
      href={href}
      target="_blank"
      rel="noreferrer"
      className="block text-accent-ink hover:underline"
    >
      {href.replace(/^https?:\/\//, '').replace(/\/$/, '')}
    </a>
  ))
}
