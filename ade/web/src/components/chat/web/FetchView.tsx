import { ArrowRight, TriangleAlert } from '@iii-workers/icons'
import { useState } from 'react'
import {
  ActionLine,
  Chip,
  MetaRow,
  StatusPill,
} from '@/components/chat/sandbox/shared'
import { eyebrowClassName } from '@/components/ui/Eyebrow'
import { Pressable } from '@/components/ui/Pressable'
import {
  Table,
  TableBody,
  TableCell,
  TableFrame,
  TableHead,
  TableHeader,
  TableRow,
  TableViewport,
} from '@/components/ui/Table'
import { JsonHighlight } from '@/lib/syntax'
import { cn } from '@/lib/utils'
import {
  type FetchRequest,
  type FetchResult,
  fetchErrorVariantLabel,
  fetchRequestSchema,
  fetchResultSchema,
  safeParseRequest,
  safeParseResponse,
} from './parsers'

interface FetchViewProps {
  input: unknown
  output: unknown
  running?: boolean
}

export function FetchView({ input, output, running }: FetchViewProps) {
  const req = safeParseRequest(fetchRequestSchema, input)
  if (!req) return null

  const method = (req.method ?? 'GET').toUpperCase()

  if (running) {
    return (
      <div className="border-t border-border">
        <MetaRow>
          <StatusPill label="fetching…" variant="default" />
          <Chip>{method}</Chip>
        </MetaRow>
        <ActionLine icon={<ArrowRight />} tone="ink">
          <span className="break-all">{req.url}</span>
        </ActionLine>
        <div className="px-3 py-3 font-mono text-body text-ink-ghost animate-pulse">
          · waiting for response…
        </div>
      </div>
    )
  }

  const result = safeParseResponse(fetchResultSchema, output)
  if (!result) return null

  if (!result.ok) {
    return <FetchErrorPane req={req} method={method} error={result} />
  }
  return <FetchSuccessPane req={req} method={method} result={result} />
}

/** Compact preview rendered while a `web::fetch` call sits in the
 approval gate. Read-only summary of method + URL + payload counts. */
export function FetchPreview({ input }: { input: unknown }) {
  const req = safeParseRequest(fetchRequestSchema, input)
  if (!req) return null
  const method = (req.method ?? 'GET').toUpperCase()
  const headerCount = req.headers ? Object.keys(req.headers).length : 0
  const hasBody = req.body != null || req.json !== undefined
  return (
    <div className="border-b border-border">
      <MetaRow>
        <StatusPill label="permission to fetch" variant="warn" />
        <Chip>{method}</Chip>
        {req.response_format ? (
          <Chip>
            <span className="iii-ui-eyebrow">format</span>
            <span className="ml-1 text-ink">{req.response_format}</span>
          </Chip>
        ) : null}
      </MetaRow>
      <ActionLine icon={<ArrowRight />} tone="ink">
        <span className="break-all">{req.url}</span>
      </ActionLine>
      <div className="px-3 py-1.5 flex flex-wrap items-center gap-1.5 border-b border-border">
        <Chip>
          <span className="iii-ui-eyebrow">headers</span>
          <span className="ml-1 text-ink tabular-nums">{headerCount}</span>
        </Chip>
        {hasBody ? (
          <Chip>
            <span className="iii-ui-eyebrow">body</span>
            <span className="ml-1 text-ink">
              {req.json !== undefined ? 'json' : 'text'}
            </span>
          </Chip>
        ) : null}
        {typeof req.timeout_ms === 'number' ? (
          <Chip>
            <span className="iii-ui-eyebrow">timeout</span>
            <span className="ml-1 text-ink tabular-nums">
              {req.timeout_ms}ms
            </span>
          </Chip>
        ) : null}
        {req.follow_redirects === false ? (
          <Chip>
            <span className={cn(eyebrowClassName, 'text-warn')}>
              no-redirect
            </span>
          </Chip>
        ) : null}
      </div>
    </div>
  )
}

/* ---------------- success pane ---------------- */

interface FetchSuccessPaneProps {
  req: FetchRequest
  method: string
  result: Extract<FetchResult, { ok: true }>
}

function FetchSuccessPane({ req, method, result }: FetchSuccessPaneProps) {
  const contentType = result.headers['content-type']
  const statusVariant = statusToVariant(result.status)
  return (
    <div className="border-t border-border">
      <MetaRow>
        <StatusPill
          label={`${result.status} ${result.status_text}`}
          variant={statusVariant}
        />
        <Chip>{method}</Chip>
        {contentType ? (
          <Chip>
            <span className="iii-ui-eyebrow">type</span>
            <span className="ml-1 text-ink">{contentType.split(';')[0]}</span>
          </Chip>
        ) : null}
        <Chip>
          <span className="iii-ui-eyebrow">format</span>
          <span className="ml-1 text-ink">{result.response_format}</span>
        </Chip>
        {result.bytes_truncated ? (
          <Chip className="bg-warn-muted text-warn">
            <span>Truncated</span>
          </Chip>
        ) : null}
        {result.redirect_chain && result.redirect_chain.length > 0 ? (
          <Chip>
            <span className="iii-ui-eyebrow">redirects</span>
            <span className="ml-1 text-ink tabular-nums">
              {result.redirect_chain.length}
            </span>
          </Chip>
        ) : null}
      </MetaRow>
      <ActionLine icon={<ArrowRight />} tone="ink">
        <span className="break-all">{req.url}</span>
      </ActionLine>
      {result.parse_error ? (
        <ActionLine icon={<TriangleAlert />} tone="warn">
          parse error: {result.parse_error}
        </ActionLine>
      ) : null}
      {result.redirect_chain && result.redirect_chain.length > 0 ? (
        <RedirectChain chain={result.redirect_chain} />
      ) : null}
      <ResponseHeaders headers={result.headers} />
      <Body result={result} />
    </div>
  )
}

function RedirectChain({ chain }: { chain: string[] }) {
  return (
    <div className="px-3 py-1.5 border-b border-border flex flex-col gap-0.5">
      <div className="iii-ui-eyebrow">redirect chain</div>
      {chain.map((url) => (
        <div key={url} className="font-mono text-xs text-ink-faint break-all">
          → {url}
        </div>
      ))}
    </div>
  )
}

function ResponseHeaders({ headers }: { headers: Record<string, string> }) {
  const [open, setOpen] = useState(false)
  const entries = Object.entries(headers)
  if (entries.length === 0) return null
  return (
    <div className="border-b border-border">
      <Pressable
        onClick={() => setOpen((v) => !v)}
        className="w-full px-3 py-1.5 flex items-center justify-between gap-2 text-left hover:bg-surface-hover cursor-pointer"
        aria-expanded={open}
      >
        <span className="iii-ui-eyebrow">headers · {entries.length}</span>
        <span
          aria-hidden
          className={cn(
            'text-ink-ghost transition-transform duration-(--motion-duration-control) inline-block text-meta',
            open && 'rotate-90',
          )}
        >
          ▸
        </span>
      </Pressable>
      {open ? (
        <div className="border-t border-border">
          <TableViewport>
            <TableFrame>
              <Table density="compact" aria-label="Response headers">
                <TableHeader>
                  <TableRow>
                    <TableHead className="w-[30%]">Header</TableHead>
                    <TableHead>Value</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {entries.map(([key, value]) => (
                    <TableRow key={key}>
                      <TableCell>
                        <span className="font-code wrap-anywhere whitespace-normal text-ink-faint">
                          {key}
                        </span>
                      </TableCell>
                      <TableCell>
                        {/* A cell keeps to one line, and the frame cuts what
                            is longer: a long value has to break. */}
                        <span className="font-code break-all whitespace-normal text-ink">
                          {value}
                        </span>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </TableFrame>
          </TableViewport>
        </div>
      ) : null}
    </div>
  )
}

function Body({ result }: { result: Extract<FetchResult, { ok: true }> }) {
  if (result.response_format === 'base64') {
    return (
      <div className="px-3 py-2 border-b border-border">
        <div className="flex items-center gap-2 mb-1.5">
          <Chip>
            <span>Base64</span>
          </Chip>
          <span className="font-mono text-meta text-ink-faint tabular-nums">
            {result.body.length} chars
          </span>
        </div>
        <pre className="font-mono text-xs leading-[1.5] text-ink-faint whitespace-pre-wrap break-all m-0">
          <code>{truncateString(result.body, 600)}</code>
        </pre>
      </div>
    )
  }

  const jsonString = jsonStringFromResult(result)
  if (jsonString != null) {
    return <JsonHighlight code={jsonString} wrap />
  }

  if (result.body.length === 0) {
    return (
      <div className="px-3 py-3 font-mono text-body text-ink-ghost">
        · empty body
      </div>
    )
  }

  return (
    <pre className="font-mono text-body leading-[1.55] text-ink whitespace-pre-wrap break-words m-0 px-3 py-2">
      <code>{result.body}</code>
    </pre>
  )
}

function jsonStringFromResult(
  result: Extract<FetchResult, { ok: true }>,
): string | null {
  if (result.response_format === 'json' && result.json !== undefined) {
    try {
      return JSON.stringify(result.json, null, 2)
    } catch {
      // fall through to body parse below
    }
  }
  const contentType = result.headers['content-type']
  if (contentType?.toLowerCase().includes('json') && result.body.length > 0) {
    try {
      return JSON.stringify(JSON.parse(result.body), null, 2)
    } catch {
      return null
    }
  }
  return null
}

function truncateString(value: string, max: number): string {
  if (value.length <= max) return value
  return `${value.slice(0, max)}…`
}

function statusToVariant(
  status: number,
): 'accent' | 'default' | 'warn' | 'alert' {
  if (status >= 500) return 'alert'
  if (status >= 400) return 'warn'
  if (status >= 300) return 'default'
  if (status >= 200) return 'accent'
  return 'default'
}

/* ---------------- error pane ---------------- */

interface FetchErrorPaneProps {
  req: FetchRequest
  method: string
  error: Extract<FetchResult, { ok: false }>
}

function FetchErrorPane({ req, method, error }: FetchErrorPaneProps) {
  return (
    <div className="border-t border-border">
      <MetaRow>
        <StatusPill
          label={fetchErrorVariantLabel(error.error)}
          variant="warn"
        />
        <Chip>{method}</Chip>
        {typeof error.status === 'number' ? (
          <Chip>
            <span className="iii-ui-eyebrow">status</span>
            <span className="ml-1 text-ink tabular-nums">{error.status}</span>
          </Chip>
        ) : null}
        <Chip>
          <span className="iii-ui-eyebrow">code</span>
          <span className="ml-1 text-ink">{error.error}</span>
        </Chip>
      </MetaRow>
      <ActionLine icon={<ArrowRight />} tone="ink">
        <span className="break-all">{req.url}</span>
      </ActionLine>
      <div className="px-3 py-3 flex flex-col gap-2 bg-warn-muted ml-0">
        <pre className="font-mono text-body leading-[1.55] text-ink whitespace-pre-wrap break-words m-0">
          <code>{error.message}</code>
        </pre>
      </div>
    </div>
  )
}
