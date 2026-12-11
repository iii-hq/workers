// Copied from ade/ui/src/catalog/SchemaTable.tsx (private to the ADE page). Keep the two in step until they move to a shared package.
/**
 * A JSON Schema as a field table: name, type, required, default, and the
 * schema's own description, nested objects indented under their parent.
 *
 * A schema this cannot flatten into fields (`oneOf` unions, `$ref` chains,
 * custom keywords) falls back to the raw draft-07 JSON rather than to an
 * empty table — see the `rows.length === 0` branch. This view exists because
 * an operator reading "what does this function take" should not have to parse
 * draft-07 by eye — the same reason the registry site renders functions as
 * docs rather than as JSON.
 */

import {
  Chip,
  IconButton,
  JsonHighlight,
  Table,
  TableBody,
  TableCell,
  TableFrame,
  TableHead,
  TableHeader,
  TableRow,
  TableViewport,
} from '@iii-dev/console-ui'
import { useCopyFlash } from '@iii-dev/console-ui/hooks'
import { Check, Copy, X } from '@iii-workers/icons'
import type { CSSProperties } from 'react'

const MAX_DEPTH = 3

export function CopyIconButton({ value, label }: { value: string; label: string }) {
  const { state, copy } = useCopyFlash(value, 2000)
  return (
    <IconButton
      type="button"
      label={state === 'copied' ? 'Copied' : state === 'failed' ? 'Copy failed' : label}
      onClick={copy}
      className="mcp-ui-copy"
      data-state={state}
    >
      <span className="mcp-ui-swap" aria-hidden>
        <Copy className="from" />
        <Check className="to" />
        <X className="fail" />
      </span>
    </IconButton>
  )
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** `type` may be a string, a nullable union, or implied by the keywords. */
function typeName(schema: Record<string, unknown>): string {
  const t = schema.type
  if (typeof t === 'string') return t
  if (Array.isArray(t)) {
    const named = t.filter((x) => typeof x === 'string' && x !== 'null')
    const nullable = t.includes('null')
    if (named.length > 0) {
      return `${named.join(' | ')}${nullable ? '?' : ''}`
    }
  }
  if (Array.isArray(schema.enum)) return 'enum'
  if (isRecord(schema.properties)) return 'object'
  if (schema.items !== undefined) return 'array'
  if (Array.isArray(schema.oneOf) || Array.isArray(schema.anyOf)) return 'union'
  if (typeof schema.$ref === 'string')
    return schema.$ref.split('/').pop() ?? 'ref'
  return 'any'
}

interface Row {
  path: string
  name: string
  type: string
  required: boolean
  description?: string
  defaultValue?: string
  enumValues?: string
  depth: number
}

function collect(
  schema: unknown,
  depth: number,
  prefix: string,
  out: Row[],
): void {
  if (!isRecord(schema) || depth > MAX_DEPTH) return
  const props = isRecord(schema.properties) ? schema.properties : null
  if (!props) return
  const required = new Set(
    Array.isArray(schema.required)
      ? schema.required.filter((k): k is string => typeof k === 'string')
      : [],
  )
  // Required fields first: they are what a caller must supply.
  const keys = Object.keys(props)
  const ordered = [
    ...keys.filter((k) => required.has(k)),
    ...keys.filter((k) => !required.has(k)),
  ]
  for (const key of ordered) {
    const field = props[key]
    if (!isRecord(field)) continue
    out.push({
      path: `${prefix}${key}`,
      name: key,
      type: typeName(field),
      required: required.has(key),
      description:
        typeof field.description === 'string' ? field.description : undefined,
      defaultValue:
        field.default !== undefined ? JSON.stringify(field.default) : undefined,
      enumValues: Array.isArray(field.enum)
        ? field.enum.map((v) => JSON.stringify(v)).join(' · ')
        : undefined,
      depth,
    })
    collect(field, depth + 1, `${prefix}${key}.`, out)
    const items = field.items
    if (isRecord(items)) collect(items, depth + 1, `${prefix}${key}[].`, out)
  }
}

/** Field names a caller can type, for the invoke editor's completions. */
export function schemaFieldNames(schema: unknown): string[] {
  const rows: Row[] = []
  collect(schema, 0, '', rows)
  return [...new Set(rows.map((r) => r.name))]
}

export function SchemaTable({
  schema,
  empty,
  label,
}: {
  schema: unknown
  empty: string
  /** Section name (`Input`, `Output`): heads the table with the schema's
      title, a field count and a copy action. Without it the schema's own
      title and description head the table. */
  label?: string
}) {
  const rows: Row[] = []
  collect(schema, 0, '', rows)

  const title =
    isRecord(schema) && typeof schema.title === 'string' ? schema.title : null
  const description =
    isRecord(schema) && typeof schema.description === 'string'
      ? schema.description
      : null
  const top = rows.filter((r) => r.depth === 0)
  const required = top.filter((r) => r.required).length

  const section = label ? (
    <div className="mcp-ui-schema-section">
      <h3 className="label">{label}</h3>
      {title ? <span className="type-name">{title}</span> : null}
      <span className="summary">
        {rows.length > 0
          ? `${top.length} field${top.length === 1 ? '' : 's'}${required ? ` · ${required} required` : ''}`
          : null}
      </span>
      {schema !== undefined && schema !== null ? (
        <CopyIconButton
          value={JSON.stringify(schema, null, 2)}
          label={`Copy ${label.toLowerCase()} schema`}
        />
      ) : null}
    </div>
  ) : null

  if (schema === undefined || schema === null) {
    return (
      <div className="mcp-ui-schema">
        {section}
        <div className="mcp-ui-note">{empty}</div>
      </div>
    )
  }

  if (rows.length === 0) {
    // A schema with no properties is still information: a scalar response, a
    // free-form object. Show it rather than claiming there is nothing.
    return (
      <div className="mcp-ui-schema">
        {section}
        <JsonHighlight
          code={JSON.stringify(schema, null, 2)}
          className="mcp-ui-json"
          wrap
        />
      </div>
    )
  }

  return (
    <div className="mcp-ui-schema">
      {section}
      {label && description ? (
        <p className="mcp-ui-schema-desc">{description}</p>
      ) : null}
      {!label && (title || description) ? (
        <div className="mcp-ui-schema-head">
          {title ? <h3 className="title">{title}</h3> : null}
          {description ? <p className="desc">{description}</p> : null}
        </div>
      ) : null}
      <TableViewport className="mcp-ui-schema-table">
        <TableFrame>
          <Table aria-label={title ? `${title} fields` : 'Schema fields'}>
            <TableHeader>
              <TableRow>
                <TableHead className="field-column">Field</TableHead>
                <TableHead className="type-column">Type</TableHead>
                <TableHead>Description</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map((row) => (
                <TableRow key={row.path}>
                  <TableCell>
                    <div className="field-line">
                      <span
                        className="field"
                        style={
                          {
                            '--schema-indent': `${row.depth * 0.75}rem`,
                          } as CSSProperties
                        }
                      >
                        {row.name}
                      </span>
                      {row.required ? (
                        <Chip className="required">required</Chip>
                      ) : null}
                    </div>
                  </TableCell>
                  <TableCell>
                    <span className="type">{row.type}</span>
                  </TableCell>
                  <TableCell>
                    <div className="notes">
                      {row.description ? (
                        <div className="desc">{row.description}</div>
                      ) : null}
                      {row.enumValues ? (
                        <div className="enum">One of {row.enumValues}</div>
                      ) : null}
                      {row.defaultValue ? (
                        <div className="default">
                          Default {row.defaultValue}
                        </div>
                      ) : null}
                    </div>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </TableFrame>
      </TableViewport>
    </div>
  )
}
