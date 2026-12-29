import type { Host } from '@iii-dev/console-ui'
import { listSurfaces, listTemplates } from './data'
import type { SurfaceRecord, SurfaceSummary, SurfaceTemplate } from './types'

type TemplateRow = Pick<SurfaceTemplate, 'template_id' | 'title' | 'updated_at_ms'>

export interface Library {
  surfaces: SurfaceSummary[]
  templates: TemplateRow[]
}

export async function readLibrary(host: Host, sessionId: string): Promise<Library> {
  const [{ surfaces }, { templates }] = await Promise.all([listSurfaces(host, sessionId), listTemplates(host, sessionId)])
  // The template response also contains the whole data model and component tree.
  return { surfaces, templates: templates.map(({ template_id, title, updated_at_ms }) => ({ template_id, title, updated_at_ms })) }
}

/** A write replaces the whole session. Use only newer rows of the same library. */
export function updateLibrary(library: Library, event: unknown, sessionId: string): Library | undefined {
  const change = event as { scope?: string; key?: string; new_value?: {
    session_id: string
    surfaces: SurfaceRecord[]
    templates: SurfaceTemplate[]
  } } | null
  const value = change?.new_value
  if (change?.scope !== 'a2ui' || change.key !== sessionId || value?.session_id !== sessionId) return
  if (!Array.isArray(value.surfaces) || value.surfaces.length !== library.surfaces.length) return
  if (!Array.isArray(value.templates) || value.templates.length !== library.templates.length) return
  const templates = new Map(library.templates.map((row) => [row.template_id, row]))
  for (const template of value.templates) {
    const known = templates.get(template?.template_id)
    if (!known || known.updated_at_ms !== template.updated_at_ms || known.title !== template.title) return
    templates.delete(known.template_id)
  }
  const byId = new Map(value.surfaces.map((surface) => [surface?.surface_id, surface]))
  const surfaces: SurfaceSummary[] = []
  let changed = false
  for (const row of library.surfaces) {
    const next = byId.get(row.surface_id)
    if (!next || next.session_id !== sessionId || !Number.isSafeInteger(next.revision) || !Number.isSafeInteger(next.updated_at_ms)) return
    if (next.revision <= row.revision) {
      // An id can be reused after a deletion.
      if (next.updated_at_ms > row.updated_at_ms) return
      surfaces.push(row)
      continue
    }
    if (next.updated_at_ms < row.updated_at_ms || !Array.isArray(next.components) || !Array.isArray(next.bindings)
      || typeof next.pinned !== 'boolean' || typeof next.title !== 'string'
      || next.catalog_id !== row.catalog_id || next.protocol_version !== row.protocol_version) return
    surfaces.push({
      ...row,
      title: next.title,
      revision: next.revision,
      updated_at_ms: next.updated_at_ms,
      pinned: next.pinned,
      component_count: next.components.length,
      binding_count: next.bindings.length,
    })
    changed = true
  }
  if (!changed) return library
  surfaces.sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.updated_at_ms - a.updated_at_ms ||
    (a.surface_id < b.surface_id ? -1 : a.surface_id > b.surface_id ? 1 : 0))
  return { ...library, surfaces }
}
