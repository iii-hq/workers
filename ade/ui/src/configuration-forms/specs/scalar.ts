import { judgeProvider, model, number, object, password, select, stringList, text, toggle } from '../spec-helpers'
import { choice, type WorkerConfigurationSpec } from '../types'
import { sandboxCatalogChoices } from './sandbox-catalog'

const actionable = { path: 'profile', in: ['agent_actionable'] } as const
const reviewAssistant = { path: 'profile', in: ['review_assistant'] } as const
const filtered = { path: 'profile', in: ['agent_actionable', 'review_assistant'] } as const

const guidanceDescription = 'Add this worker’s usage guidance to agent system prompts. Changes apply live.'

export const scalarWorkerSpecs: readonly WorkerConfigurationSpec[] = [
  {
    id: 'a2ui',
    title: 'A2UI',
    description: 'Composition defaults and safety budgets for generated interfaces.',
    sections: [
      {
        title: 'Composer',
        fields: [
          text('composer_model', 'Model', 'Optional model override for UI composition.', { optional: true }),
          text('composer_provider', 'Provider', 'Optional provider paired with the model override.', {
            optional: true,
          }),
          number('max_output_tokens', 'Maximum output tokens', 'Output budget for one composition or repair call.', {
            min: 1,
          }),
          number(
            'max_composer_input_bytes',
            'Maximum composer input bytes',
            'Largest UTF-8 prompt sent to the composer.',
            { min: 1 },
          ),
          number('repair_attempts', 'Repair attempts', 'Additional correction calls after an invalid response.', {
            min: 0,
            max: 3,
          }),
        ],
      },
      {
        title: 'Surface limits',
        fields: [
          number('max_surfaces_per_session', 'Surfaces per session', undefined, { min: 1 }),
          number('max_history_per_surface', 'History per surface', undefined, { min: 1 }),
          number('max_templates_per_session', 'Templates per session', undefined, { min: 1 }),
          number('max_components_per_surface', 'Components per surface', undefined, { min: 1 }),
          number('max_description_bytes', 'Description bytes', undefined, { min: 1 }),
          number('max_data_bytes', 'Data model bytes', undefined, { min: 1 }),
          number('max_surface_bytes', 'Surface bytes', undefined, { min: 1 }),
          number('max_session_bytes', 'Session bytes', undefined, { min: 1 }),
        ],
      },
      {
        title: 'Actions',
        fields: [
          toggle(
            'forward_actions',
            'Forward ADE actions',
            'Send actions back to the originating Harness session.',
            { defaultValue: true },
          ),
        ],
      },
    ],
    expectedFields: [
      'composer_model',
      'composer_provider',
      'max_output_tokens',
      'max_composer_input_bytes',
      'repair_attempts',
      'max_surfaces_per_session',
      'max_history_per_surface',
      'max_templates_per_session',
      'max_components_per_surface',
      'max_description_bytes',
      'max_data_bytes',
      'max_surface_bytes',
      'max_session_bytes',
      'forward_actions',
    ],
  },
  {
    id: 'canvas',
    title: 'Canvas',
    description: 'Limits for stored canvas sources and catalog responses.',
    sections: [
      {
        title: 'Limits',
        fields: [
          number('max_source_bytes', 'Maximum source bytes', 'Largest Excalidraw or Mermaid source accepted.', {
            min: 1,
          }),
          number('max_list', 'Maximum list size', 'Most canvas records returned by one list call.', { min: 1 }),
        ],
      },
    ],
    expectedFields: ['max_source_bytes', 'max_list'],
  },
  {
    id: 'computer',
    title: 'Computer',
    description: 'Session, capture, connection and sandbox desktop defaults.',
    legacyWrapper: 'computer',
    sections: [
      {
        title: 'Sessions',
        fields: [
          text('default_endpoint', 'Default endpoint', 'Guest executor endpoint used when a session omits one.'),
          select('os', 'Operating system label', [
            choice('linux', 'Linux'),
            choice('macos', 'macOS'),
            choice('windows', 'Windows'),
            choice('android', 'Android'),
          ]),
          number('max_sessions', 'Maximum sessions', undefined, { min: 1 }),
          number('idle_stop_ms', 'Idle stop (ms)', 'Zero disables the idle sweep.', { min: 0 }),
          number('command_timeout_ms', 'Command timeout (ms)', undefined, { min: 1 }),
          number('connect_timeout_ms', 'Connection timeout (ms)', undefined, { min: 1 }),
        ],
      },
      {
        title: 'Capture',
        fields: [
          number('screencast_fps', 'Screencast FPS', 'Live view frame-rate cap, for every desktop.', { min: 1 }),
          number(
            'max_screenshot_dimension',
            'Maximum screenshot dimension',
            "Longest image edge in pixels, for this machine and remote desktops. A sandbox's images are its display width and height.",
            { min: 320, max: 4096 },
          ),
          number('screenshot_quality', 'JPEG quality', 'For this machine, sandbox and remote desktops.', {
            min: 1,
            max: 100,
          }),
          toggle(
            'screen_capture_preflight',
            'Screen capture preflight',
            'Ask macOS for Screen Recording before starting a native session.',
            { defaultValue: true },
          ),
        ],
      },
      {
        title: 'Sandbox desktop',
        fields: [
          select(
            'sandbox_image',
            'Image',
            [],
            "Booted when a session names no image. The list is iii-sandbox's custom_images (name — OCI ref); add an OCI image there, in sandbox-libkrun's configuration.",
            {
              optional: true,
              placeholder: 'Every session names its image',
              optionsFrom: { functionId: 'sandbox::catalog::list', choices: sandboxCatalogChoices },
            },
          ),
          number(
            'sandbox_memory_mb',
            'Memory (MB)',
            "RAM of the desktop's VM; unset is 2048, enough for a browser. 0 uses iii-sandbox's default (512).",
            { min: 0, optional: true, placeholder: '2048' },
          ),
          number('sandbox_cpus', 'CPUs', "vCPUs of the desktop's VM; unset is 2. 0 uses iii-sandbox's default (1).", {
            min: 0,
            optional: true,
            placeholder: '2',
          }),
          number('sandbox_width', 'Display width', undefined, { min: 1 }),
          number('sandbox_height', 'Display height', undefined, { min: 1 }),
          toggle('sandbox_network', 'Network access', 'Allow sandbox-backed desktops to reach the network.', {
            defaultValue: true,
          }),
          number('sandbox_idle_timeout_secs', 'Sandbox idle timeout (seconds)', undefined, { min: 1 }),
        ],
      },
      {
        title: 'Run',
        fields: [
          judgeProvider(
            'judge_provider',
            'Decision model',
            'computer::run',
            "The decision model computer::run asks to pick each step. The default follows the caller's session, then the decision model hub's own choice.",
          ),
        ],
      },
    ],
    expectedFields: [
      'default_endpoint',
      'os',
      'max_sessions',
      'idle_stop_ms',
      'screencast_fps',
      'max_screenshot_dimension',
      'screenshot_quality',
      'command_timeout_ms',
      'connect_timeout_ms',
      'sandbox_image',
      'sandbox_memory_mb',
      'sandbox_cpus',
      'sandbox_width',
      'sandbox_height',
      'sandbox_network',
      'sandbox_idle_timeout_secs',
      'screen_capture_preflight',
      'judge_provider',
    ],
  },
  {
    id: 'cursor',
    title: 'Cursor',
    description: 'Backend, credentials, process paths and RPC budgets for Cursor agents.',
    sections: [
      {
        title: 'Backend',
        fields: [
          select('local_backend', 'Local backend', [
            choice('cli-acp', 'Cursor Agent CLI'),
            choice('sdk-bridge', 'SDK bridge'),
          ]),
          text('agent_binary', 'Agent binary', 'Optional path to the official Cursor Agent CLI.'),
          text('bridge_binary', 'Bridge binary', 'Path to the separately installed SDK bridge.'),
          password('api_key', 'API key', 'Environment reference or key used by the SDK bridge.'),
          text('workspace', 'Workspace', 'Default workspace for local and cloud processes.'),
        ],
      },
      {
        title: 'Runtime',
        fields: [
          number('startup_timeout_ms', 'Startup timeout (ms)', undefined, { min: 1 }),
          number('shutdown_timeout_ms', 'Shutdown timeout (ms)', undefined, { min: 1 }),
          number('rpc_timeout_ms', 'RPC timeout (ms)', undefined, { min: 1 }),
          number('max_frame_bytes', 'Maximum frame bytes', undefined, { min: 1 }),
          text('events_stream', 'Events stream'),
          text('raw_events_stream', 'Raw events stream'),
        ],
      },
    ],
    expectedFields: [
      'local_backend',
      'agent_binary',
      'api_key',
      'bridge_binary',
      'workspace',
      'startup_timeout_ms',
      'shutdown_timeout_ms',
      'rpc_timeout_ms',
      'max_frame_bytes',
      'events_stream',
      'raw_events_stream',
    ],
  },
  {
    id: 'document',
    title: 'Document',
    description: 'Extraction, embedded-asset and OCR budgets.',
    sections: [
      {
        title: 'Extraction',
        fields: [
          number('max_input_bytes', 'Maximum input bytes', undefined, { min: 1 }),
          number('max_chars', 'Maximum characters', 'Zero disables the returned-text cap.', { min: 0 }),
          number('preview_chars', 'Preview characters', undefined, { min: 0 }),
          number('max_assets', 'Maximum assets', undefined, { min: 0 }),
          number('max_asset_bytes', 'Maximum bytes per asset', undefined, { min: 1 }),
          number('max_assets_total_bytes', 'Maximum total asset bytes', undefined, { min: 1 }),
        ],
      },
      {
        title: 'OCR',
        fields: [
          text('ocr_model', 'OCR model', 'Optional vision model used when a call names none.', { optional: true }),
          number('max_ocr_pages', 'Maximum OCR pages', undefined, { min: 1 }),
          number('ocr_timeout_ms', 'OCR timeout (ms)', undefined, { min: 1 }),
          number('ocr_render_settle_ms', 'Render settle time (ms)', undefined, { min: 0 }),
          toggle('ocr_cache', 'Cache OCR results', undefined, { defaultValue: true }),
        ],
      },
    ],
    expectedFields: [
      'max_input_bytes',
      'max_chars',
      'preview_chars',
      'max_assets',
      'max_asset_bytes',
      'max_assets_total_bytes',
      'ocr_model',
      'max_ocr_pages',
      'ocr_timeout_ms',
      'ocr_render_settle_ms',
      'ocr_cache',
    ],
  },
  {
    id: 'editor',
    title: 'Editor',
    description: 'Diff, file, search and Git operation limits.',
    sections: [
      {
        title: 'Limits',
        fields: [
          number('max_diff_bytes', 'Maximum diff bytes', undefined, { min: 1 }),
          number('diff_context_lines', 'Diff context lines', undefined, { min: 0 }),
          number('find_limit', 'Find result limit', undefined, { min: 1 }),
          number('max_find_candidates', 'Maximum find candidates', undefined, { min: 1 }),
          number('max_file_bytes', 'Maximum file bytes', undefined, { min: 1 }),
          number('search_max_matches', 'Maximum search matches', undefined, { min: 1 }),
          number('git_timeout_ms', 'Git timeout (ms)', undefined, { min: 1 }),
        ],
      },
    ],
    expectedFields: [
      'max_diff_bytes',
      'diff_context_lines',
      'find_limit',
      'max_find_candidates',
      'max_file_bytes',
      'search_max_matches',
      'git_timeout_ms',
    ],
  },
  {
    id: 'fp',
    title: 'Functional pipeline',
    description: 'Prompt guidance for the functional pipeline worker.',
    sections: [
      {
        title: 'Agent guidance',
        fields: [toggle('inject_guidance', 'Inject guidance', guidanceDescription, { defaultValue: true })],
      },
    ],
    expectedFields: ['inject_guidance'],
  },
  {
    id: 'github',
    title: 'GitHub',
    description: 'GitHub CLI authentication, execution limits, PR webhooks and agent notifications.',
    sections: [
      {
        title: 'CLI',
        fields: [
          text('gh_executable', 'GitHub CLI executable', 'Binary name or absolute path.'),
          password('token', 'Token', 'Optional token or environment reference.', { optional: true }),
        ],
      },
      {
        title: 'Limits',
        fields: [
          number('default_timeout_ms', 'Default timeout (ms)', undefined, { min: 1 }),
          number('max_timeout_ms', 'Maximum timeout (ms)', undefined, { min: 1 }),
          number('max_output_bytes', 'Maximum output bytes', undefined, { min: 1 }),
        ],
      },
      {
        title: 'PR webhooks',
        fields: [
          object('webhooks', 'Webhook monitor', [
            toggle('enabled', 'Enabled', 'Durable PR webhook monitoring. Activation requires a worker restart.'),
            text('storage_path', 'Storage path', 'Private, persistent SQLite file; not a network filesystem.'),
            text('tunnel_id', 'Tunnel id', 'Public ingress tunnel used for GitHub deliveries.'),
            text('queue', 'Queue', 'Durable queue that processes deliveries and notifications.'),
            number('max_body_bytes', 'Maximum body bytes', undefined, { min: 1 }),
            number('max_pending', 'Maximum pending jobs', undefined, { min: 1 }),
            number(
              'max_watch_days',
              'Maximum watch duration (days)',
              'At most 30: each watch holds a tunnel lease, and leases last at most 30 days. Applies to new watches.',
              { min: 1, max: 30 },
            ),
            number(
              'orphan_grace_minutes',
              'Orphan grace (minutes)',
              'Stop a watch only after it has had no listener for this long. One-shot agent wakes re-arm at the end of a turn, so keep it longer than a turn. 0 stops immediately.',
              { min: 0, max: 1440 },
            ),
          ]),
        ],
      },
      {
        title: 'Agent notifications',
        fields: [
          object(
            'webhooks.notifications',
            'Delivery policy',
            [
              select(
                'profile',
                'Profile',
                [
                  choice('agent_actionable', 'Agent actionable (failures, new comments and reviews)'),
                  choice('review_assistant', 'Review assistant (compact reviews and batched CI)'),
                  choice('all', 'All events (full stream, no filtering)'),
                ],
                'Each profile shows only the settings it uses. All events delivers every event unfiltered and has no settings.',
              ),
              toggle('ignore_self', 'Ignore own activity', 'Drop comments/reviews by the authenticated gh login (discovered automatically).', {
                visibleWhen: actionable,
              }),
              number('quiet_ms', 'Quiet window (ms)', 'Send after this much silence; each new event restarts it.', {
                min: 0,
                visibleWhen: actionable,
              }),
              number('max_wait_ms', 'Maximum wait (ms)', 'Never hold a digest longer than this after its first event.', {
                min: 0,
                max: 900000,
                visibleWhen: actionable,
              }),
              number('max_items', 'Maximum items per digest', 'Extra items are counted, not sent.', {
                min: 1,
                max: 100,
                visibleWhen: actionable,
              }),
              number('batch_window_ms', 'Batch window (ms)', 'Coalesce CI failures before notifying.', {
                min: 0,
                max: 60000,
                visibleWhen: reviewAssistant,
              }),
              toggle('notify_ci_failures', 'Notify CI failures', undefined, { visibleWhen: reviewAssistant }),
              toggle('notify_ci_success', 'Notify CI success', 'Only for the success checks below.', {
                visibleWhen: reviewAssistant,
              }),
              stringList('success_checks', 'Success checks', 'check_run:<name>, workflow_run:<name> or status:<context>.', {
                itemLabel: 'Selector',
                visibleWhen: reviewAssistant,
              }),
              number('max_comment_chars', 'Maximum comment characters', 'The full text stays in event-detail.', {
                min: 1,
                max: 8000,
                visibleWhen: filtered,
              }),
              stringList('ignored_actors', 'Ignored actors', 'Logins whose comments and reviews never notify.', {
                itemLabel: 'Login',
                visibleWhen: filtered,
              }),
              toggle('suppress_bot_noise', 'Suppress bot noise', 'Drop known informational bot templates.', {
                visibleWhen: filtered,
              }),
              toggle('notify_resolved_threads', 'Notify resolved threads', undefined, { visibleWhen: filtered }),
            ],
            'Default for every agent; a github::pr::on-event observer can override it with its notifications arg. Changes apply live.',
          ),
        ],
      },
    ],
    expectedFields: [
      'gh_executable',
      'token',
      'default_timeout_ms',
      'max_timeout_ms',
      'max_output_bytes',
      'webhooks.enabled',
      'webhooks.storage_path',
      'webhooks.tunnel_id',
      'webhooks.queue',
      'webhooks.max_body_bytes',
      'webhooks.max_pending',
      'webhooks.max_watch_days',
      'webhooks.orphan_grace_minutes',
      'webhooks.notifications.profile',
      'webhooks.notifications.ignore_self',
      'webhooks.notifications.quiet_ms',
      'webhooks.notifications.max_wait_ms',
      'webhooks.notifications.max_items',
      'webhooks.notifications.max_comment_chars',
      'webhooks.notifications.ignored_actors[]',
      'webhooks.notifications.suppress_bot_noise',
      'webhooks.notifications.batch_window_ms',
      'webhooks.notifications.success_checks[]',
      'webhooks.notifications.notify_ci_failures',
      'webhooks.notifications.notify_ci_success',
      'webhooks.notifications.notify_resolved_threads',
    ],
  },
  {
    id: 'memory',
    title: 'Memory',
    description: 'Storage, recall, extraction, learned-rule and embedding behavior.',
    sections: [
      {
        title: 'Storage and recall',
        fields: [
          text('data_dir', 'Data directory'),
          text('default_bank', 'Default bank'),
          toggle('inject_rules', 'Inject rules', undefined, { defaultValue: true }),
          toggle('inject_memories', 'Inject memories', undefined, { defaultValue: true }),
          toggle('recall_in_automation', 'Recall in automation sessions', 'Off, sessions of kind automation (workflow nodes, kanban dispatches, sentinel investigations and the like, and their sub-agents) get only rules and pinned memories.'),
          toggle('agent_notes_in_captured', 'Agent notes in captured sessions', 'On, a captured user session is also asked to save a verified finding its messages do not state, such as one seen only in tool output.'),
          number('recall_limit', 'Recall limit', undefined, { min: 1 }),
          number('recall_budget_tokens', 'Recall token budget', undefined, { min: 1 }),
          number('pinned_limit', 'Pinned memories per turn', 'Over the cap, the most recently updated are shown.', { min: 0 }),
          number('pinned_max_chars', 'Pinned character budget', undefined, { min: 0 }),
          number('decay_half_life_days', 'Recency half-life (days)', undefined, { min: 1 }),
          number('retire_expired_after_days', 'Retire finished work after (days)', 'A ticket, pull request or commit line is retired this many days after it was last stated, unless tagged transient or stating a change. 0 keeps them.', { min: 0 }),
        ],
      },
      {
        title: 'Extraction',
        fields: [
          toggle('extraction_enabled', 'Extract memories', undefined, { defaultValue: true }),
          model('extraction_model', 'Extraction model', 'Automatic uses the default model of the first usable provider.', {
            automatic: true,
          }),
          number('extraction_window', 'Message window', undefined, { min: 1 }),
          number('extraction_timeout_ms', 'Extraction timeout (ms)', undefined, { min: 1 }),
          number('max_memories_per_turn', 'Memories per turn', undefined, { min: 1 }),
        ],
      },
      {
        title: 'Learning and embeddings',
        fields: [
          toggle('rule_learning_enabled', 'Learn standing rules', undefined, { defaultValue: true }),
          number('max_rule_chars', 'Rule character budget', undefined, { min: 1 }),
          number('learned_max_chars', 'Learned rule size cap', '0 turns the cap off.', { min: 0 }),
          toggle('embeddings_enabled', 'Use embeddings', undefined, { defaultValue: true }),
          text('embedding_model', 'Embedding model', 'Empty uses the provider default.'),
        ],
      },
    ],
    expectedFields: [
      'data_dir',
      'default_bank',
      'inject_rules',
      'inject_memories',
      'recall_in_automation',
      'agent_notes_in_captured',
      'recall_limit',
      'recall_budget_tokens',
      'pinned_limit',
      'pinned_max_chars',
      'extraction_enabled',
      'extraction_model',
      'extraction_window',
      'extraction_timeout_ms',
      'max_memories_per_turn',
      'rule_learning_enabled',
      'max_rule_chars',
      'learned_max_chars',
      'decay_half_life_days',
      'retire_expired_after_days',
      'embeddings_enabled',
      'embedding_model',
    ],
  },
  {
    id: 'openwiki',
    title: 'OpenWiki',
    description: 'Generation model, writer concurrency and refresh defaults.',
    sections: [
      {
        title: 'Generation',
        fields: [
          text('model', 'Model'),
          number('max_parallel', 'Parallel writers', undefined, { min: 1, max: 16 }),
          select('refresh_default', 'Refresh cadence', [
            choice('off', 'Off'),
            choice('3h', 'Every 3 hours'),
            choice('6h', 'Every 6 hours'),
            choice('12h', 'Every 12 hours'),
            choice('daily', 'Daily'),
            choice('weekly', 'Weekly'),
          ]),
        ],
      },
    ],
    expectedFields: ['model', 'max_parallel', 'refresh_default'],
  },
  {
    id: 'pdf',
    title: 'PDF',
    description: 'Parsing limits and text-versus-scan classification thresholds.',
    sections: [
      {
        title: 'Extraction',
        fields: [
          number('max_input_bytes', 'Maximum input bytes', undefined, { min: 1 }),
          number('max_chars', 'Maximum characters', 'Zero disables the returned-text cap.', { min: 0 }),
          number('preview_chars', 'Preview characters', undefined, { min: 0 }),
          number('max_items', 'Maximum items', undefined, { min: 1 }),
        ],
      },
      {
        title: 'Classification',
        fields: [
          number('classify_sample_pages', 'Sample pages', undefined, { min: 1 }),
          number('min_text_ops_per_page', 'Minimum text operations per page', undefined, { min: 0 }),
          number('text_page_ratio_threshold', 'Text page ratio threshold', undefined, { min: 0, max: 1, step: 0.01 }),
        ],
      },
    ],
    expectedFields: [
      'max_input_bytes',
      'max_chars',
      'preview_chars',
      'max_items',
      'classify_sample_pages',
      'min_text_ops_per_page',
      'text_page_ratio_threshold',
    ],
  },
  {
    id: 'sandbox-code-runner',
    title: 'Sandbox code runner',
    description: 'Live configuration shared with the Harness prompt.',
    sections: [
      {
        title: 'Agent guidance',
        fields: [toggle('inject_guidance', 'Inject guidance', guidanceDescription, { defaultValue: true })],
      },
    ],
    expectedFields: ['inject_guidance'],
  },
  {
    id: 'tailscale',
    title: 'Tailscale',
    description: 'ADE sharing through Tailscale Serve and Funnel.',
    legacyWrapper: 'tailscale',
    sections: [
      {
        title: 'Connection',
        fields: [
          text('tailscale_binary', 'Tailscale executable'),
          text('console_url', 'ADE URL', "Leave empty to use this project's ADE (ade::status). Otherwise a loopback HTTP(S) ADE root."),
          number('default_https_port', 'Default HTTPS port', undefined, { min: 1, max: 65535 }),
          number('command_timeout_ms', 'Command timeout (ms)', undefined, { min: 1 }),
        ],
      },
      {
        title: 'Public sharing',
        fields: [toggle('allow_funnel', 'Allow Funnel', 'Permit public Tailscale Funnel shares.')],
      },
    ],
    expectedFields: ['tailscale_binary', 'console_url', 'default_https_port', 'allow_funnel', 'command_timeout_ms'],
  },
  {
    id: 'vscode',
    title: 'VS Code',
    description: 'VS Code Server process paths, listener range and lifecycle timeouts.',
    sections: [
      {
        title: 'Runtime',
        fields: [
          text('code_executable', 'VS Code executable'),
          text('data_dir', 'Data directory'),
          text('bind_host', 'Bind host'),
        ],
      },
      {
        title: 'Ports and lifecycle',
        fields: [
          number('port_min', 'First port', undefined, { min: 1, max: 65535 }),
          number('port_max', 'Last port', undefined, { min: 1, max: 65535 }),
          number('start_timeout_ms', 'Start timeout (ms)', undefined, { min: 1 }),
          number('stop_grace_ms', 'Stop grace period (ms)', undefined, { min: 1 }),
        ],
      },
    ],
    expectedFields: [
      'code_executable',
      'data_dir',
      'bind_host',
      'port_min',
      'port_max',
      'start_timeout_ms',
      'stop_grace_ms',
    ],
  },
  {
    id: 'web',
    title: 'Web fetch',
    description: 'Network, response and transformation limits for web::fetch.',
    sections: [
      {
        title: 'Timeouts and responses',
        fields: [
          number('default_timeout_ms', 'Default timeout (ms)', undefined, { min: 1 }),
          number('max_timeout_ms', 'Maximum timeout (ms)', undefined, { min: 1 }),
          number('default_response_bytes', 'Default response bytes', undefined, { min: 1 }),
          number('max_response_bytes', 'Maximum response bytes', undefined, { min: 1 }),
          number('max_transform_bytes', 'Maximum transform bytes', undefined, { min: 1 }),
          number('max_redirects', 'Maximum redirects', undefined, { min: 0 }),
        ],
      },
      {
        title: 'Network behavior',
        fields: [
          text('user_agent', 'User agent'),
          toggle('allow_loopback', 'Allow loopback', 'Other private address ranges remain blocked.', {
            defaultValue: true,
          }),
          toggle('inject_guidance', 'Inject guidance', guidanceDescription, { defaultValue: true }),
        ],
      },
    ],
    expectedFields: [
      'default_timeout_ms',
      'max_timeout_ms',
      'default_response_bytes',
      'max_response_bytes',
      'max_transform_bytes',
      'max_redirects',
      'user_agent',
      'allow_loopback',
      'inject_guidance',
    ],
  },
  {
    id: 'workflow',
    title: 'Workflow',
    description: 'Pending-call sweep, dispatch and retry behavior.',
    sections: [
      {
        title: 'Execution',
        fields: [
          number('default_pending_timeout_ms', 'Pending timeout (ms)', undefined, { min: 1 }),
          number('dispatch_timeout_ms', 'Dispatch timeout (ms)', undefined, { min: 1 }),
          number('max_node_retries', 'Node retries', undefined, { min: 0 }),
        ],
      },
      {
        title: 'Sweep and guidance',
        fields: [
          text('sweep_expression', 'Sweep schedule', 'Six-field cron expression.'),
          toggle('inject_guidance', 'Inject guidance', guidanceDescription, { defaultValue: true }),
        ],
      },
    ],
    expectedFields: [
      'default_pending_timeout_ms',
      'sweep_expression',
      'dispatch_timeout_ms',
      'max_node_retries',
      'inject_guidance',
    ],
  },
]
