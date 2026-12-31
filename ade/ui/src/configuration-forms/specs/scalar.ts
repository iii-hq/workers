import { embeddingProviderChoices } from '../memory-providers'
import { judgeProvider, model, number, object, password, select, stringList, text, toggle } from '../spec-helpers'
import { choice, type WorkerConfigurationSpec } from '../types'
import { sandboxCatalogChoices } from './sandbox-catalog'

const actionable = { path: 'profile', in: ['agent_actionable'] } as const
const reviewAssistant = { path: 'profile', in: ['review_assistant'] } as const
const filtered = { path: 'profile', in: ['agent_actionable', 'review_assistant'] } as const

const guidanceDescription = 'Adds this worker’s usage tips to agent prompts.'

export const scalarWorkerSpecs: readonly WorkerConfigurationSpec[] = [
  {
    id: 'a2ui',
    title: 'A2UI',
    description: 'Limits for generated interfaces.',
    sections: [
      {
        title: 'Composer',
        fields: [
          text('composer_model', 'Model', 'Overrides the model that builds interfaces.', { optional: true }),
          text('composer_provider', 'Provider', 'Provider for that model.', {
            optional: true,
          }),
          number('max_output_tokens', 'Maximum output tokens', 'Per build or repair call.', {
            min: 1,
          }),
          number('max_composer_input_bytes', 'Maximum composer input bytes', 'Largest prompt sent to the composer.', {
            min: 1,
          }),
          number('repair_attempts', 'Repair attempts', 'Extra tries after an invalid response.', {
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
          toggle('forward_actions', 'Forward ADE actions', 'Sends actions back to the chat that made the interface.', {
            defaultValue: true,
          }),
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
    id: 'chat-server',
    title: 'Chat server',
    description: "Where the team's messages are kept, and how large a file may be.",
    sections: [
      {
        title: 'Storage',
        fields: [
          text('data_path', 'Folder', 'Messages and files. Read when the worker starts.'),
          number('max_file_mb', 'Largest file (MB)', 'Read when the worker starts.', { min: 1, max: 200 }),
        ],
      },
      {
        title: 'This computer',
        fields: [
          toggle(
            'host_can_chat',
            'Chat from this computer',
            "Lets this engine's own pages in as the host, without a token. Leave it off when several people reach this computer directly.",
            { defaultValue: false },
          ),
        ],
      },
    ],
    expectedFields: ['data_path', 'max_file_mb', 'host_can_chat'],
  },
  {
    id: 'computer',
    title: 'Computer',
    description: 'Desktop sessions, capture and sandbox.',
    legacyWrapper: 'computer',
    sections: [
      {
        title: 'Sessions',
        fields: [
          text('default_endpoint', 'Default endpoint', 'Used when a session names no endpoint.'),
          select('os', 'Operating system label', [
            choice('linux', 'Linux'),
            choice('macos', 'macOS'),
            choice('windows', 'Windows'),
            choice('android', 'Android'),
          ]),
          number('max_sessions', 'Maximum sessions', undefined, { min: 1 }),
          number('idle_stop_ms', 'Idle stop (ms)', 'Zero never stops idle sessions.', { min: 0 }),
          number('command_timeout_ms', 'Command timeout (ms)', undefined, { min: 1 }),
          number('connect_timeout_ms', 'Connection timeout (ms)', undefined, { min: 1 }),
        ],
      },
      {
        title: 'Capture',
        fields: [
          number('screencast_fps', 'Screencast FPS', 'Live view frame-rate cap.', { min: 1 }),
          number(
            'max_screenshot_dimension',
            'Maximum screenshot dimension',
            'Longest edge in pixels. Sandboxes use their display size.',
            { min: 320, max: 4096 },
          ),
          number('screenshot_quality', 'JPEG quality', undefined, {
            min: 1,
            max: 100,
          }),
          toggle(
            'screen_capture_preflight',
            'Screen capture preflight',
            'Asks macOS for Screen Recording access before a local session.',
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
            "Used when a session names no image. Add images in sandbox-libkrun's settings.",
            {
              optional: true,
              placeholder: 'Every session names its image',
              optionsFrom: { functionId: 'sandbox::catalog::list', choices: sandboxCatalogChoices },
            },
          ),
          number(
            'sandbox_memory_mb',
            'Memory (MB)',
            'Empty is 2048, enough for a browser. 0 uses the sandbox default (512).',
            { min: 0, optional: true, placeholder: '2048' },
          ),
          number('sandbox_cpus', 'CPUs', 'Empty is 2. 0 uses the sandbox default (1).', {
            min: 0,
            optional: true,
            placeholder: '2',
          }),
          number('sandbox_width', 'Display width', undefined, { min: 1 }),
          number('sandbox_height', 'Display height', undefined, { min: 1 }),
          toggle('sandbox_network', 'Network access', 'Sandbox desktops can reach the network.', {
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
            'Picks each step of a run. Default follows the calling chat.',
          ),
        ],
      },
      {
        title: 'SnapShots',
        fields: [
          toggle(
            'snapshots',
            'SnapShots',
            'A shortcut in any Mac app puts a picture of its front window into your chat’s draft. macOS asks for Screen Recording, which it needs to see the window.',
          ),
          select(
            'snapshots_shortcut',
            'Shortcut',
            [
              choice('shift', 'Both Shift keys'),
              choice('control', 'Both Control keys'),
              choice('option', 'Both Option keys'),
              choice('command', 'Both Command keys'),
            ],
            'Press the left and the right one together.',
            { placeholder: 'Both Shift keys' },
          ),
          toggle(
            'snapshots_text',
            'With the window’s text',
            'Adds what the window says as a text file, without its password fields. Needs Accessibility in macOS’s settings.',
          ),
          stringList('snapshots_never', 'Never capture', 'More apps, by name. Known password managers never are.'),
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
      'snapshots',
      'snapshots_shortcut',
      'snapshots_text',
      'snapshots_never[]',
    ],
  },
  {
    id: 'cursor',
    title: 'Cursor',
    description: 'Cursor agent backend and limits.',
    sections: [
      {
        title: 'Backend',
        fields: [
          select('local_backend', 'Local backend', [
            choice('cli-acp', 'Cursor Agent CLI'),
            choice('sdk-bridge', 'SDK bridge'),
          ]),
          text('agent_binary', 'Agent binary', 'Path to the Cursor Agent CLI.'),
          text('bridge_binary', 'Bridge binary', 'Path to the SDK bridge, installed separately.'),
          password('api_key', 'API key', 'Key for the SDK bridge, or an environment reference.'),
          text('workspace', 'Workspace', 'Default workspace for Cursor agents.'),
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
    description: 'Document reading limits.',
    sections: [
      {
        title: 'Extraction',
        fields: [
          number('max_input_bytes', 'Maximum input bytes', undefined, { min: 1 }),
          number('max_chars', 'Maximum characters', 'Zero means no limit.', { min: 0 }),
          number('preview_chars', 'Preview characters', undefined, { min: 0 }),
          number('max_assets', 'Maximum assets', undefined, { min: 0 }),
          number('max_asset_bytes', 'Maximum bytes per asset', undefined, { min: 1 }),
          number('max_assets_total_bytes', 'Maximum total asset bytes', undefined, { min: 1 }),
        ],
      },
      {
        title: 'OCR',
        fields: [
          text('ocr_model', 'OCR model', 'Vision model used when a call names none.', { optional: true }),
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
    description: 'Editor limits.',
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
    description: 'Agent guidance.',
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
    description: 'GitHub CLI, PR webhooks and agent alerts.',
    sections: [
      {
        title: 'CLI',
        fields: [
          text('gh_executable', 'GitHub CLI executable', 'Binary name or absolute path.'),
          password('token', 'Token', 'Token or environment reference.', { optional: true }),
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
            toggle('enabled', 'Enabled', 'Watches PRs through webhooks. Turning on needs a worker restart.'),
            text('storage_path', 'Storage path', 'Private SQLite file. Not on a network drive.'),
            text('tunnel_id', 'Tunnel id', 'Public tunnel GitHub delivers to.'),
            text('queue', 'Queue', 'Queue that processes deliveries.'),
            number('max_body_bytes', 'Maximum body bytes', undefined, { min: 1 }),
            number('max_pending', 'Maximum pending jobs', undefined, { min: 1 }),
            number(
              'max_watch_days',
              'Maximum watch duration (days)',
              'Up to 30, the tunnel lease limit. Applies to new watches.',
              { min: 1, max: 30 },
            ),
            number(
              'orphan_grace_minutes',
              'Stop with no listener after (minutes)',
              'Keep it longer than a turn. 0 stops at once.',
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
                  choice('agent_actionable', 'Actionable: failures, comments and reviews'),
                  choice('review_assistant', 'Review assistant: reviews and batched CI'),
                  choice('all', 'All events, unfiltered'),
                ],
                'Which PR events reach agents.',
              ),
              toggle('ignore_self', 'Ignore own activity', 'Skips comments and reviews by your gh login.', {
                visibleWhen: actionable,
              }),
              number('quiet_ms', 'Quiet window (ms)', 'Sends after this much silence. New events restart it.', {
                min: 0,
                visibleWhen: actionable,
              }),
              number('max_wait_ms', 'Maximum wait (ms)', 'Longest a digest waits after its first event.', {
                min: 0,
                max: 900000,
                visibleWhen: actionable,
              }),
              number('max_items', 'Maximum items per digest', 'Extra items are counted, not sent.', {
                min: 1,
                max: 100,
                visibleWhen: actionable,
              }),
              number('batch_window_ms', 'Batch window (ms)', 'Groups CI failures before notifying.', {
                min: 0,
                max: 60000,
                visibleWhen: reviewAssistant,
              }),
              toggle('notify_ci_failures', 'Notify CI failures', undefined, { visibleWhen: reviewAssistant }),
              toggle('notify_ci_success', 'Notify CI success', 'Only for the success checks below.', {
                visibleWhen: reviewAssistant,
              }),
              stringList(
                'success_checks',
                'Success checks',
                'check_run:<name>, workflow_run:<name> or status:<context>.',
                {
                  itemLabel: 'Selector',
                  visibleWhen: reviewAssistant,
                },
              ),
              number('max_comment_chars', 'Maximum comment characters', 'The full text stays in event-detail.', {
                min: 1,
                max: 8000,
                visibleWhen: filtered,
              }),
              stringList('ignored_actors', 'Ignored actors', 'Logins whose comments and reviews never notify.', {
                itemLabel: 'Login',
                visibleWhen: filtered,
              }),
              toggle('suppress_bot_noise', 'Suppress bot noise', 'Skips known informational bot comments.', {
                visibleWhen: filtered,
              }),
              toggle('notify_resolved_threads', 'Notify resolved threads', undefined, { visibleWhen: filtered }),
            ],
            'Default for every agent. An observer can override it.',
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
    description: 'What agents remember and recall.',
    sections: [
      {
        title: 'Privacy',
        fields: [
          toggle(
            'local_only',
            'Local only',
            'Blocks every model call Memory would make outside this machine. Memory consolidation has its own model setting.',
          ),
        ],
      },
      {
        title: 'Extraction',
        fields: [
          toggle('extraction_enabled', 'Extract memories', undefined, { defaultValue: true }),
          model(
            'extraction_model',
            'Extraction model',
            "Automatic uses your first available provider's default model.",
            {
              automatic: true,
              localOnlyKey: 'local_only',
            },
          ),
          number('extraction_window', 'Message window', undefined, { min: 1 }),
          number('extraction_timeout_ms', 'Extraction timeout (ms)', undefined, { min: 1 }),
          number('max_memories_per_turn', 'Memories per turn', undefined, { min: 1 }),
        ],
      },
      {
        title: 'Embeddings',
        description:
          'A new provider or model embeds every memory again, which a remote provider may charge for. No memory is lost, and recall matches words until it finishes.',
        fields: [
          toggle('embeddings_enabled', 'Use embeddings', undefined, { defaultValue: true }),
          select(
            'embedding_provider',
            'Embedding provider',
            [],
            'Lists the running providers that can embed. Automatic takes the first one.',
            {
              optional: true,
              placeholder: 'Automatic',
              emptyLabel: 'Automatic',
              optionsFrom: { functionId: 'router::embed::providers', choices: embeddingProviderChoices },
            },
          ),
          text('embedding_model', 'Embedding model', 'Empty uses the provider default.'),
        ],
      },
      {
        title: 'Storage and recall',
        fields: [
          text('data_dir', 'Data directory'),
          text('default_bank', 'Default bank'),
          toggle('inject_rules', 'Inject rules', undefined, { defaultValue: true }),
          toggle('inject_memories', 'Inject memories', undefined, { defaultValue: true }),
          toggle(
            'recall_in_automation',
            'Recall in automation sessions',
            'Automated runs, like workflows, recall memories too.',
          ),
          toggle(
            'agent_notes_in_captured',
            'Agent notes in captured sessions',
            'Captured chats also save findings seen only in function output.',
          ),
          number('recall_limit', 'Recall limit', undefined, { min: 1 }),
          number('recall_budget_tokens', 'Recall token budget', undefined, { min: 1 }),
          number('pinned_limit', 'Pinned memories per turn', 'Past the cap, the newest are shown.', { min: 0 }),
          number('pinned_max_chars', 'Pinned character budget', undefined, { min: 0 }),
          number('decay_half_life_days', 'Recency half-life (days)', undefined, { min: 1 }),
          number(
            'retire_expired_after_days',
            'Retire finished work after (days)',
            'Ticket, PR and commit notes retire after this many days. 0 keeps them.',
            { min: 0 },
          ),
        ],
      },
      {
        title: 'Learned rules',
        fields: [
          toggle('rule_learning_enabled', 'Learn standing rules', undefined, { defaultValue: true }),
          number('max_rule_chars', 'Rule character budget', undefined, { min: 1 }),
          number('learned_max_chars', 'Learned rule size cap', '0 turns the cap off.', { min: 0 }),
        ],
      },
    ],
    expectedFields: [
      'local_only',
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
      'embedding_provider',
      'embedding_model',
    ],
  },
  {
    id: 'openwiki',
    title: 'OpenWiki',
    description: 'Wiki generation defaults.',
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
    description: 'PDF reading limits.',
    sections: [
      {
        title: 'Extraction',
        fields: [
          number('max_input_bytes', 'Maximum input bytes', undefined, { min: 1 }),
          number('max_chars', 'Maximum characters', 'Zero means no limit.', { min: 0 }),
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
    description: 'Agent guidance.',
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
    description: 'Share the ADE over Tailscale.',
    legacyWrapper: 'tailscale',
    sections: [
      {
        title: 'Connection',
        fields: [
          text('tailscale_binary', 'Tailscale executable'),
          text('console_url', 'ADE URL', "Empty uses this project's ADE. Otherwise a loopback HTTP(S) URL."),
          number('default_https_port', 'Default HTTPS port', undefined, { min: 1, max: 65535 }),
          number('command_timeout_ms', 'Command timeout (ms)', undefined, { min: 1 }),
        ],
      },
      {
        title: 'Public sharing',
        fields: [toggle('allow_funnel', 'Allow Funnel', 'Lets you share the ADE publicly with Funnel.')],
      },
    ],
    expectedFields: ['tailscale_binary', 'console_url', 'default_https_port', 'allow_funnel', 'command_timeout_ms'],
  },
  {
    id: 'vscode',
    title: 'VS Code',
    description: 'VS Code Server paths, ports and timeouts.',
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
    description: 'Web fetch limits.',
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
          toggle('allow_loopback', 'Allow loopback', 'Other private addresses stay blocked.', {
            defaultValue: true,
          }),
          toggle('inject_guidance', 'Inject guidance', guidanceDescription, { defaultValue: true }),
          text(
            'page_reader',
            'Page reader',
            'Leave blank or name a trusted worker other than web. It receives page URLs and caller context. Verify that it checks its own connections and redirects.',
            { optional: true },
          ),
          toggle(
            'page_reader_allow_query',
            'Send query strings to the page reader',
            'Allow the reader to receive URLs with query strings, including signed links and access tokens.',
            { defaultValue: false },
          ),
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
      'page_reader',
      'page_reader_allow_query',
    ],
  },
  {
    id: 'workflow',
    title: 'Workflow',
    description: 'Workflow timeouts and retries.',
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
