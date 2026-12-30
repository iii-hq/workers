// biome-ignore-all lint/suspicious/noTemplateCurlyInString: these literals intentionally exercise ${VAR} configuration templates.
import type { ComponentProps, ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import {
  BrowserConfigEditor,
  BrowserConfigForm,
  browserConfigurationValue,
  migrateBrowserConfiguration,
  numberFromInput,
} from '.'
import { booleanLiteralForRawValue, numberLiteralForRawValue } from './template-values'

vi.mock('@iii-dev/console-ui', () => ({
  Badge: ({ children }: { children?: ReactNode }) => <span>{children}</span>,
  Button: ({ children, ...props }: ComponentProps<'button'>) => (
    <button type="button" {...props}>
      {children}
    </button>
  ),
  Card: ({ children, ...props }: { children?: ReactNode }) => <div {...props}>{children}</div>,
  Eyebrow: ({ children }: { children?: ReactNode }) => <div>{children}</div>,
  IconButton: ({ children, ...props }: ComponentProps<'button'>) => (
    <button type="button" {...props}>
      {children}
    </button>
  ),
  StatusDot: () => null,
  // The console's Select (shadcn); a native element is enough to read the
  // field markup these tests check.
  Select: ({
    options,
    onChange: _onChange,
    ...props
  }: { options?: ReadonlyArray<{ value: string; label: string }>; onChange?: unknown } & Record<
    string,
    unknown
  >) => (
    <select {...props}>
      {(options ?? []).map((option) => (
        <option key={option.value} value={option.value}>
          {option.label}
        </option>
      ))}
    </select>
  ),
  Input: ({ preserveCase: _preserveCase, onChange: _onChange, ...props }: Record<string, unknown>) => (
    <input {...props} />
  ),
  SettingsList: ({ children, ...props }: { children?: ReactNode }) => <div {...props}>{children}</div>,
  SettingsSection: ({
    title,
    description,
    children,
    ...props
  }: {
    title?: ReactNode
    description?: ReactNode
    children?: ReactNode
  }) => (
    <section {...props}>
      {title}
      {description}
      {children}
    </section>
  ),
  SettingsRow: ({
    label,
    description,
    meta,
    control,
    className,
  }: {
    label: ReactNode
    description?: ReactNode
    meta?: ReactNode
    control?: ReactNode
    className?: string
  }) => (
    <div className={className}>
      {label}
      {description}
      {meta}
      {control}
    </div>
  ),
  StatusPanel: () => null,
  ConfirmDialog: () => null,
  Switch: (props: ComponentProps<'input'>) => <input {...props} type="checkbox" />,
  // Base UI tabs, flattened: the list and every trigger render, and each
  // panel renders whatever the form put in it.
  Tabs: ({ children, className }: { children?: ReactNode; className?: string }) => (
    <div className={className}>{children}</div>
  ),
  TabsList: ({ children, ...props }: ComponentProps<'div'>) => (
    <div role="tablist" {...props}>
      {children}
    </div>
  ),
  TabsTrigger: ({ children, icon: _icon, value, ...props }: ComponentProps<'button'> & { icon?: ReactNode }) => (
    <button type="button" role="tab" data-value={value} {...props}>
      {children}
    </button>
  ),
  TabsContent: ({ children, value, className }: { children?: ReactNode; value: string; className?: string }) => (
    <div role="tabpanel" data-value={value} className={className}>
      {children}
    </div>
  ),
}))

vi.mock('@iii-dev/console-ui/hooks', () => ({
  useContainerNarrow: () => ({ ref: () => {}, narrow: false }),
}))

const value = {
  executable: '/opt/chrome',
  data_dir: './data/browser',
  headless: true,
  max_sessions: 4,
  console_buffer: 500,
  network_buffer: 500,
  viewport_width: 1280,
  viewport_height: 800,
  default_timeout_ms: 30_000,
  max_timeout_ms: 120_000,
  inactive_after_ms: 1_800_000,
  screenshot_quality: 60,
  frame_density: 2,
  allowed_schemes: ['http', 'https', 'file'],
  max_snapshot_nodes: 2_000,
  default_origin_policy: { access: 'deny' },
  origin_policies: {
    'https://app.example.com': {
      access: 'allow',
      downloads: 'deny',
      uploads: 'deny',
      scripting: 'allow',
    },
  },
  allow_history_access: true,
  allow_cookie_import: true,
  allow_attach: false,
  scrapling: {
    security_mode: 'safe',
    chromium_executable: '/opt/scraping-chrome',
    allow_loopback: false,
    defaults: {
      impersonate: 'chrome',
      headless: true,
      network_idle: false,
      proxy: '',
      include_html: false,
    },
    max_bulk_concurrency: 5,
    max_sessions: 8,
    session_idle_timeout_s: 900,
    adaptive_storage_path: './data/scrapling/elements.db',
    adaptive_max_bytes: 268_435_456,
    inject_guidance: true,
  },
}

function renderSection(selection: Parameters<typeof BrowserConfigEditor>[0]['selection']) {
  return renderToStaticMarkup(
    <BrowserConfigEditor
      selection={selection}
      value={value}
      errors={new Map()}
      onChange={() => {}}
    />,
  )
}

describe('BrowserConfigEditor schema parity', () => {
  it('renders every public top-level configuration field', () => {
    const html = [
      renderSection('launch'),
      renderSection('viewport'),
      renderSection('limits'),
      renderSection('behavior'),
      renderSection('access'),
      renderSection('scraping'),
    ].join('')

    for (const field of [
      'engine',
      'executable',
      'data_dir',
      'headless',
      'max_sessions',
      'console_buffer',
      'network_buffer',
      'viewport_width',
      'viewport_height',
      'default_timeout_ms',
      'max_timeout_ms',
      'inactive_after_ms',
      'screenshot_quality',
      'frame_density',
      'live_video',
      'allowed_schemes',
      'max_snapshot_nodes',
      'render_pdf_max_bytes',
      'render_pdf_max_concurrent',
      'render_pdf_timeout_ms',
      'default_origin_policy',
      'origin_policies',
      'allow_history_access',
      'allow_cookie_import',
      'allow_attach',
      'allowed_proxies',
      'blocked_hosts',
      'allowed_hosts',
      'scrapling',
    ]) {
      expect(html).toContain(`data-field="${field}`)
    }
  })

  it('limits concurrent PDF renders to two by default', () => {
    const input = renderSection('limits').match(/<input[^>]*data-field="render_pdf_max_concurrent"[^>]*>/)?.[0]
    expect(input).toContain('placeholder="2"')
    expect(input).toContain('min="1"')
  })

  it('shows the overall PDF render deadline in milliseconds', () => {
    const input = renderSection('limits').match(/<input[^>]*data-field="render_pdf_timeout_ms"[^>]*>/)?.[0]
    expect(input).toContain('placeholder="90000"')
    expect(input).toContain('min="1"')
  })

  it('shows the transport-safe PDF limit when no size is configured', () => {
    const input = renderSection('limits').match(/<input[^>]*data-field="render_pdf_max_bytes"[^>]*>/)?.[0]
    expect(input).toContain('placeholder="49283072"')
  })

  it('edits the proxies a private tab may use as a list, empty by default', () => {
    // The fixture names no allowed_proxies: the form shows the empty default.
    const empty = renderToStaticMarkup(
      <BrowserConfigEditor selection="access" value={value} errors={new Map()} onChange={() => {}} />,
    )
    const input = empty.match(/<input[^>]*data-field="allowed_proxies"[^>]*>/)?.[0] ?? ''
    expect(input).toContain('value=""')
    expect(input).toContain('placeholder="socks5://127.0.0.1:1080"')
    const listed = renderToStaticMarkup(
      <BrowserConfigEditor
        selection="access"
        value={{ ...value, allowed_proxies: ['socks5://127.0.0.1:1080', 'http://127.0.0.1:8080'] }}
        errors={new Map()}
        onChange={() => {}}
      />,
    )
    expect(listed).toContain('value="socks5://127.0.0.1:1080, http://127.0.0.1:8080"')
  })

  it('edits the blocked hosts and their exceptions as lists', () => {
    const html = renderToStaticMarkup(
      <BrowserConfigEditor
        selection="access"
        value={{ ...value, blocked_hosts: ['10.*', '*:3113'], allowed_hosts: ['auth.internal.example:443'] }}
        errors={new Map()}
        onChange={() => {}}
      />,
    )
    const field = (name: string) => html.match(new RegExp(`<input[^>]*data-field="${name}"[^>]*>`))?.[0] ?? ''
    expect(field('blocked_hosts')).toContain('value="10.*, *:3113"')
    expect(field('allowed_hosts')).toContain('value="auth.internal.example:443"')
  })

  it('offers the live view frame density with its range, half steps, default and help', () => {
    const { frame_density: _set, ...unset } = value
    const html = renderToStaticMarkup(
      <BrowserConfigEditor
        selection="viewport"
        value={unset}
        errors={new Map()}
        onChange={() => {}}
      />,
    )
    const input = html.match(/<input[^>]*data-field="frame_density"[^>]*>/)?.[0] ?? ''
    expect(input).toContain('min="1"')
    expect(input).toContain('max="3"')
    expect(input).toContain('step="0.5"')
    expect(input).toContain('placeholder="2"')
    expect(input).toContain('inputMode="decimal"')
    expect(html).toContain('Use 1 on small hosts with many tabs')
  })

  it('stores a number field as a number, decimals only where the field takes them', () => {
    expect(numberFromInput('1.5', true)).toBe(1.5)
    expect(numberFromInput('2', true)).toBe(2)
    expect(numberFromInput('1.5')).toBe('1.5')
    expect(numberFromInput('60')).toBe(60)
    expect(numberFromInput('-1', true)).toBe('-1')
    expect(numberFromInput('${FRAME_DENSITY:2}', true)).toBe('${FRAME_DENSITY:2}')
    expect(numberFromInput('  ', true)).toBeUndefined()
  })

  it('renders every Scrapling setting as a dedicated control', () => {
    const html = renderSection('scraping')
    for (const field of [
      'scrapling.security_mode',
      'scrapling.chromium_executable',
      'scrapling.allow_loopback',
      'scrapling.defaults.impersonate',
      'scrapling.defaults.headless',
      'scrapling.defaults.network_idle',
      'scrapling.defaults.proxy',
      'scrapling.defaults.include_html',
      'scrapling.max_bulk_concurrency',
      'scrapling.max_sessions',
      'scrapling.session_idle_timeout_s',
      'scrapling.adaptive_storage_path',
      'scrapling.adaptive_max_bytes',
      'scrapling.inject_guidance',
    ]) {
      expect(html).toContain(`data-field="${field}"`)
    }
  })

  it('renders separate decisions for fallback and per-origin policies', () => {
    const html = renderSection('access')
    for (const capability of ['access', 'downloads', 'uploads', 'scripting']) {
      expect(html).toContain(`data-field="default_origin_policy.${capability}"`)
      expect(html).toContain(`data-field="origin_policies.https://app.example.com.${capability}"`)
    }
  })

  it('reads and atomically migrates a legacy browser envelope', () => {
    const legacy = {
      executable: '/stale/flat/chrome',
      deployment: { keep: true },
      browser: {
        ...value,
        executable: '/legacy/chrome',
        future_browser_setting: { keep: true },
      },
    }

    const editable = browserConfigurationValue(legacy)
    expect(editable.executable).toBe('/legacy/chrome')

    const migrated = migrateBrowserConfiguration(legacy, {
      ...editable,
      executable: '/edited/chrome',
    })
    expect(migrated).not.toHaveProperty('browser')
    expect(migrated.executable).toBe('/edited/chrome')
    expect(migrated.deployment).toEqual({ keep: true })
    expect(migrated.future_browser_setting).toEqual({ keep: true })
  })

  it('renders wrapped browser settings instead of stale flat siblings', () => {
    const html = renderToStaticMarkup(
      <BrowserConfigEditor
        selection="launch"
        value={browserConfigurationValue({
          executable: '/stale/flat/chrome',
          browser: { ...value, executable: '/legacy/chrome' },
        })}
        errors={new Map()}
        onChange={() => {}}
      />,
    )
    expect(html).toContain('value="/legacy/chrome"')
    expect(html).not.toContain('/stale/flat/chrome')
  })

  it('keeps number and boolean environment templates visible until explicitly replaced', () => {
    const html = renderToStaticMarkup(
      <BrowserConfigEditor
        selection="launch"
        value={{
          ...value,
          max_sessions: '${MAX_SESSIONS:6}',
          headless: '${HEADLESS:false}',
        }}
        errors={new Map()}
        onChange={() => {}}
      />,
    )

    expect(html).toContain('value="${MAX_SESSIONS:6}"')
    expect(html).toContain('value="${HEADLESS:false}"')
    expect(html.match(/data-environment-template="true"/g)).toHaveLength(2)
    expect(html).toContain('Use 6')
    expect(html).toContain('Use off')
    expect(numberLiteralForRawValue('${MAX_SESSIONS:6}', 4)).toBe(6)
    expect(booleanLiteralForRawValue('${HEADLESS:false}', true)).toBe(false)
  })

  it('lays the sections out as tabs, with only the selected one rendered', () => {
    const html = renderToStaticMarkup(
      <BrowserConfigForm id="browser" schema={{}} value={value} errors={new Map()} onChange={() => {}} />,
    )
    const tabs = [...html.matchAll(/role="tab"[^>]*>([^<]*)</g)].map((match) => match[1])
    expect(tabs).toEqual(['Launch', 'Viewport', 'Capture limits', 'Behavior', 'Access policy', 'Scraping'])
    expect(html).toContain('aria-label="Browser settings"')
    expect(html.match(/role="tabpanel"/g)).toHaveLength(6)
    expect(html).toContain('data-field="engine"')
    expect(html).not.toContain('data-field="viewport_width"')
    expect(html).toContain('title="headless · 4 live tabs"')
  })
})
