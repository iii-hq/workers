import {
  dynamicMap,
  model,
  number,
  object,
  objectMap,
  password,
  permissionRules,
  select,
  stringList,
  text,
  toggle,
  variant,
  variantOption,
} from '../spec-helpers'
import { choice, type WorkerConfigurationSpec } from '../types'

const thinkingChoices = [
  choice('minimal', 'Minimal'),
  choice('low', 'Low'),
  choice('medium', 'Medium'),
  choice('high', 'High'),
  choice('xhigh', 'Extra high'),
]

export const agentCollectionWorkerSpecs: readonly WorkerConfigurationSpec[] = [
  {
    id: 'acp-client',
    title: 'ACP agents',
    description: 'Agent CLIs you can chat with.',
    sections: [
      {
        title: 'Agents',
        fields: [
          objectMap(
            'agents',
            'Agents',
            'Agent',
            { name: '', command: '', args: [] },
            [
              text('name', 'Name', 'Shown in chats. Up to 48 characters.'),
              text('command', 'Command', 'A program on the worker’s PATH, or an absolute path.', {
                placeholder: 'opencode',
              }),
              stringList('args', 'Arguments', undefined, { itemLabel: 'Argument', placeholder: 'acp' }),
              dynamicMap('env', 'Environment', 'Stored as plain text. Don’t put secrets here.', {
                keyLabel: 'Variable name',
                valueLabel: 'Value',
                addLabel: 'Add variable',
              }),
              text(
                'mode',
                'Mode',
                'Empty uses the agent’s default. Modes like auto run commands with no iii approval.',
                { optional: true },
              ),
              text('cwd', 'Working folder', 'Used when a chat has no folder. Absolute path; `~` isn’t expanded.', {
                optional: true,
              }),
              toggle('disabled', 'Disabled', 'Keeps the entry but turns the agent off.', { defaultValue: false }),
            ],
            'Lowercase letters, digits and dashes, starting with a letter. Up to 60 characters. `client` is reserved.',
            { keyLabel: 'Agent id', keySeparator: '-', summaryPaths: [['name'], ['command']] },
          ),
        ],
      },
      {
        title: 'Timeouts',
        fields: [
          number('idle_timeout_s', 'Idle stop (s)', 'Stops an idle agent after this long.', {
            min: 1,
            max: 604800,
            optional: true,
            placeholder: '600',
          }),
          number('turn_idle_timeout_s', 'Turn stall limit (s)', 'Fails a turn when the agent is silent this long.', {
            min: 1,
            max: 604800,
            optional: true,
            placeholder: '900',
          }),
          toggle(
            'iii_cli',
            'Tell agents about the iii CLI',
            'Agents learn to call iii functions with `iii call`. Applies to agents started after the change.',
            { defaultValue: true },
          ),
          select(
            'auto_allow',
            'Permission requests',
            [
              {
                value: 'true',
                label: 'Allow every request',
                description: 'Agents run commands and change files on this computer without asking you.',
              },
              {
                value: '"edits"',
                label: "Allow file changes in the chat's folder, ask for the rest",
                description:
                  "Agents read files, and change files in the chat's folder, without asking you. A command and anything else asks first.",
              },
              {
                value: 'false',
                label: 'Ask for every request',
                description: 'Each request shows in the chat for you to answer.',
              },
            ],
            'What an agent may do on this computer without asking you. With "Allow every request" it runs commands and changes files without asking. A chat where you picked a mode asks for every request.',
            { json: true, defaultValue: 'true', rawFallback: 'false' },
          ),
          toggle(
            'protocol_v2',
            'Speak ACP version 2 with Codex',
            'On: the built-in Codex speaks version 2 of ACP, so a text message sent while it works joins the running turn and command output shows in the call card. Every other agent, and an agent you add, speaks version 1 either way. Off: Codex speaks version 1 too. A change reaches agents started after it.',
            { defaultValue: true },
          ),
        ],
      },
      {
        title: 'Finding agents',
        fields: [
          toggle(
            'auto_detect',
            'Find installed agent CLIs',
            'Adds every agent CLI found on this computer. To hide one, add its id with Disabled on.',
            { defaultValue: true },
          ),
          toggle(
            'login_shell_path',
            'Read PATH from the login shell',
            'Also looks in the folders your login shell adds to PATH.',
            { defaultValue: true },
          ),
        ],
      },
    ],
    expectedFields: [
      'agents.*.name',
      'agents.*.command',
      'agents.*.args[]',
      'agents.*.env.*',
      'agents.*.mode',
      'agents.*.cwd',
      'agents.*.disabled',
      'idle_timeout_s',
      'turn_idle_timeout_s',
      'iii_cli',
      'auto_allow',
      'protocol_v2',
      'auto_detect',
      'login_shell_path',
    ],
  },
  {
    id: 'approval-gate',
    title: 'Approval gate',
    description: 'When agents must ask before running functions.',
    sections: [
      {
        title: 'Default policy',
        fields: [
          select(
            'default_mode',
            'Permission mode',
            [choice('manual', 'Manual'), choice('auto', 'Automatic'), choice('full', 'Full access')],
            'Used for chats with no approval setting of their own.',
          ),
          number(
            'grant_reask_limit',
            'Filesystem re-ask limit',
            'How often one call can ask again for folder access.',
            { min: 0 },
          ),
        ],
      },
      {
        title: 'Always ask',
        description:
          'You are asked before each of these, in every mode and whatever the rules allow. While one is on, agents cannot change settings.',
        fields: [
          stringList('always_ask', 'Other functions', 'By name, or a pattern with *.', {
            common: [
              {
                value: 'iii-cloud::handoff::push',
                label: 'Sending a fix',
                description: 'Before an agent pushes a fix to GitHub or opens its pull request.',
              },
              {
                value: 'github::pr::merge',
                label: 'Merging a pull request',
                description: 'Before an agent merges one on GitHub.',
              },
              {
                value: 'coder::delete-file',
                label: 'Deleting files',
                description: 'Before an agent deletes files in a project.',
              },
            ],
            // What the gate refuses (`FLOOR_PATTERN_REFUSED`, approval-gate/src/config.rs).
            entry: {
              pattern: /^(?!!|\/|[^/:]*[*?[{][^/:]*\/|[^/:]+\/\/|[^/:]+\/$|([^/:]+\/)?(hub|peer)::)\S+$/,
              error:
                "Write a function's name, as in shell::run, or a pattern, as in shell::*. No spaces, and no ! or / before it.",
            },
            itemLabel: 'Function',
            addLabel: 'Add function',
            emptyLabel: 'None',
            placeholder: 'shell::*',
          }),
        ],
      },
      {
        title: 'Ordered rules',
        description: 'First match wins. Prefix a function glob with ! to deny it.',
        fields: [
          permissionRules('rules', 'Permission rules', 'A function glob, or a rule with modes and argument checks.', {
            addLabel: 'Add rule',
          }),
        ],
      },
    ],
    expectedFields: [
      'default_mode',
      'rules[].shorthand',
      'rules[].function',
      'rules[].action',
      'rules[].rule_id',
      'rules[].modes[]',
      'rules[].args.*',
      'grant_reask_limit',
      'always_ask[]',
    ],
  },
  {
    id: 'claude-code',
    title: 'Claude Code',
    description: 'Claude Code defaults and terminal setup.',
    sections: [
      {
        title: 'Turn defaults',
        fields: [
          object('defaults', 'Defaults', [
            text('model', 'Model', 'Empty uses the Claude Code default.'),
            select('permission_mode', 'Permission mode', [
              choice('default', 'Default'),
              choice('acceptEdits', 'Accept edits'),
              choice('plan', 'Plan'),
              choice('bypassPermissions', 'Bypass permissions'),
            ]),
            number('max_turns', 'Maximum turns', undefined, { min: 1 }),
            text('cwd', 'Working directory'),
            text('append_system_prompt', 'Additional system prompt'),
            stringList('allowed_tools', 'Allowed tools', 'Empty uses Claude Code’s default set.', {
              itemLabel: 'Tool',
            }),
            stringList('disallowed_tools', 'Disallowed tools', undefined, { itemLabel: 'Tool' }),
          ]),
        ],
      },
      {
        title: 'Worker runtime',
        fields: [
          toggle(
            'approval_gate',
            'Route through approval gate',
            'Checks each Claude Code action against your approval rules.',
          ),
          text('claude_executable', 'Claude executable', 'Empty finds claude on your PATH.'),
          text('events_stream', 'Events stream'),
          text('raw_events_stream', 'Raw events stream'),
          toggle('iii_context', 'Add iii context to prompts', undefined, { defaultValue: true }),
          toggle(
            'external_sessions',
            'External sessions',
            'Shows every Claude Code session on the terminal host, not just this worker’s.',
          ),
        ],
      },
      {
        title: 'ADE terminal',
        fields: [
          object('terminal', 'Terminal', [
            text('executable', 'Terminal executable', 'Claude binary on the terminal host.'),
            stringList('args', 'Extra arguments', undefined, { itemLabel: 'Argument' }),
            text('workspace_dir', 'Workspace directory'),
            toggle('auto_install', 'Install when missing', undefined, { defaultValue: true }),
            toggle('setup_workspace', 'Keep workspace equipped', undefined, { defaultValue: true }),
          ]),
        ],
      },
    ],
    expectedFields: [
      'defaults.model',
      'defaults.permission_mode',
      'defaults.max_turns',
      'defaults.cwd',
      'defaults.append_system_prompt',
      'defaults.allowed_tools[]',
      'defaults.disallowed_tools[]',
      'approval_gate',
      'events_stream',
      'raw_events_stream',
      'iii_context',
      'claude_executable',
      'external_sessions',
      'terminal.executable',
      'terminal.args[]',
      'terminal.workspace_dir',
      'terminal.auto_install',
      'terminal.setup_workspace',
    ],
  },
  {
    id: 'devin',
    title: 'Devin',
    description: 'Devin API keys and CLI setup.',
    sections: [
      {
        title: 'Cloud API',
        fields: [
          password('api_key', 'API key', 'Personal or organization service token.'),
          text('org_id', 'Organization ID', 'Leave empty for personal v1 tokens.'),
          text('base_url', 'API base URL'),
          number('request_timeout_secs', 'Request timeout (seconds)', undefined, { min: 1 }),
        ],
      },
      {
        title: 'CLI agent',
        fields: [
          text('devin_executable', 'Devin executable', 'Empty finds devin on your PATH.'),
          stringList('cli_extra_args', 'Extra CLI arguments', 'Inserted before --print --.', { itemLabel: 'Argument' }),
          text('events_stream', 'Events stream'),
          text('raw_events_stream', 'Raw events stream'),
          toggle('iii_context', 'Add iii context to prompts', undefined, { defaultValue: true }),
        ],
      },
    ],
    expectedFields: [
      'api_key',
      'org_id',
      'base_url',
      'request_timeout_secs',
      'devin_executable',
      'cli_extra_args[]',
      'events_stream',
      'raw_events_stream',
      'iii_context',
    ],
  },
  {
    id: 'harness',
    title: 'Harness',
    description: 'How agent turns run and retry.',
    sections: [
      {
        title: 'Turn budgets',
        fields: [
          number('default_max_turns', 'Default maximum turns', undefined, { min: 1 }),
          number('default_pending_timeout_ms', 'Pending timeout (ms)', undefined, { min: 1 }),
          number('max_depth', 'Maximum sub-agent depth', undefined, { min: 0 }),
          number('max_children', 'Sub-agents per turn', undefined, { min: 0 }),
          number('max_validation_retries', 'Validation retries', undefined, { min: 0 }),
          number('max_transient_resumes', 'Transient resumes', undefined, { min: 0 }),
          number('idem_ttl_secs', 'Duplicate check window (seconds)', undefined, { min: 1 }),
          number('stream_coalesce_ms', 'Stream batching (ms)', 'Zero sends every update right away.', { min: 0 }),
        ],
      },
      {
        title: 'Timeouts and cleanup',
        fields: [
          number('session_timeout_ms', 'Session RPC timeout (ms)', undefined, { min: 1 }),
          number('context_timeout_ms', 'Context RPC timeout (ms)', undefined, { min: 1 }),
          number('router_timeout_ms', 'Router timeout (ms)', undefined, { min: 1 }),
          number('dispatch_timeout_ms', 'Dispatch timeout (ms)', undefined, { min: 1 }),
          text('sweep_expression', 'Pending-call sweep schedule', 'Six-field cron expression.'),
        ],
      },
      {
        title: 'Call dispatch',
        fields: [
          select(
            'call_reconciliation',
            'Argument repair',
            [choice('off', 'Off'), choice('coerce', 'Coerce'), choice('judge', 'Decision model')],
            'Fixes bad arguments before a function runs. Coerce only parses JSON sent as text. Unset uses Decision model.',
            { optional: true },
          ),
        ],
      },
      {
        title: 'Git commits',
        fields: [
          toggle('co_author', 'Co-author trailer', 'Adds “Co-authored-by: iii harness (<model>)” to agents’ commits.', {
            defaultValue: true,
          }),
        ],
      },
      {
        title: 'Top-level agents',
        fields: [
          object(
            'default_functions',
            'Default function policy',
            [
              stringList('allow', 'Allow', 'Function IDs or globs the agent can call.', {
                itemLabel: 'Function glob',
              }),
              stringList('deny', 'Deny', 'Function IDs or globs to block, even if allowed.', {
                itemLabel: 'Function glob',
              }),
              select('expose', 'Exposure mode', [choice('agent_call', 'Agent call'), choice('native', 'Native')]),
            ],
            'Functions a top-level agent gets when none are listed. Off allows none.',
            {
              optional: true,
              defaultValue: { allow: ['*'], deny: [], expose: 'agent_call' },
              disabledValue: null,
            },
          ),
          text(
            'default_filesystem_root',
            'Default filesystem root',
            'Unset uses the worker’s start folder. Enter “off” for none.',
            { optional: true },
          ),
        ],
      },
    ],
    expectedFields: [
      'default_max_turns',
      'default_pending_timeout_ms',
      'max_depth',
      'max_children',
      'max_validation_retries',
      'max_transient_resumes',
      'idem_ttl_secs',
      'session_timeout_ms',
      'context_timeout_ms',
      'router_timeout_ms',
      'dispatch_timeout_ms',
      'stream_coalesce_ms',
      'sweep_expression',
      'call_reconciliation',
      'co_author',
      'default_functions.allow[]',
      'default_functions.deny[]',
      'default_functions.expose',
      'default_filesystem_root',
    ],
  },
  {
    id: 'memory-consolidate',
    title: 'Memory consolidation',
    description: 'Cleans up duplicate and outdated memories.',
    sections: [
      {
        title: 'Schedule',
        fields: [
          toggle('enabled', 'Run scheduled passes', undefined, { defaultValue: true }),
          number('interval_hours', 'Interval (hours)', undefined, { min: 1 }),
          toggle('dry_run', 'Dry run', 'Plans changes without saving them.'),
        ],
      },
      {
        title: 'Scope and limits',
        fields: [
          stringList('banks', 'Banks', 'Only these banks are consolidated.', {
            itemLabel: 'Bank',
            emptyLabel: 'Every bank',
            addLabel: 'Add bank',
          }),
          number('max_supersedes_per_run', 'Supersedes per run', undefined, { min: 1 }),
          number('max_llm_calls_per_run', 'Model calls per run', 'Zero makes no model calls.', { min: 0 }),
        ],
      },
      {
        title: 'Model assistance',
        fields: [
          model(
            'llm_model',
            'Model',
            "Used by every model tier. Automatic uses your first available provider's default model.",
            { automatic: true },
          ),
          toggle('llm_assist_enabled', 'Judge tier', 'Confirms reorder merges and promotes standing instructions.'),
          number('promote_corroboration_threshold', 'Promotion threshold', 'Zero disables learned-rule promotion.', {
            min: 0,
          }),
          toggle('semantic_enabled', 'Semantic tier', 'Merges paraphrases and outdated states among new memories.', {
            defaultValue: true,
          }),
          toggle('promote_decisions_enabled', 'Promote tier', 'Rewrites ticket decisions so they outlive the ticket.'),
          toggle('verify_enabled', 'Verify tier', 'Checks each note against the transcript it came from.'),
          toggle(
            'alias_merge_enabled',
            'Alias merge',
            'Merges different spellings of the same entity. Close matches need model approval.',
            { defaultValue: true },
          ),
        ],
      },
    ],
    expectedFields: [
      'enabled',
      'interval_hours',
      'dry_run',
      'banks[]',
      'max_supersedes_per_run',
      'max_llm_calls_per_run',
      'llm_assist_enabled',
      'llm_model',
      'promote_corroboration_threshold',
      'semantic_enabled',
      'promote_decisions_enabled',
      'verify_enabled',
      'alias_merge_enabled',
    ],
  },
  {
    id: 'pi',
    title: 'Pi',
    description: 'Pi defaults and terminal setup.',
    sections: [
      {
        title: 'Turn defaults',
        fields: [
          object('defaults', 'Defaults', [
            text('model', 'Model', 'Empty uses Pi’s default.'),
            select('thinking_level', 'Thinking level', [choice('off', 'Off'), ...thinkingChoices]),
            text('cwd', 'Working directory'),
            stringList('tools', 'Tools', 'Empty uses Pi’s default set.', { itemLabel: 'Tool' }),
            text('agent_dir', 'Agent definitions directory'),
          ]),
        ],
      },
      {
        title: 'Runtime',
        fields: [
          text('events_stream', 'Events stream'),
          text('raw_events_stream', 'Raw events stream'),
          toggle('iii_context', 'Add iii context to prompts', undefined, { defaultValue: true }),
        ],
      },
      {
        title: 'ADE terminal',
        fields: [
          object('terminal', 'Terminal', [
            text('executable', 'Terminal executable'),
            stringList('args', 'Extra arguments', undefined, { itemLabel: 'Argument' }),
            text('workspace_dir', 'Workspace directory'),
            toggle('auto_install', 'Install when missing', undefined, { defaultValue: true }),
            toggle('setup_workspace', 'Keep workspace equipped', undefined, { defaultValue: true }),
            text('auth_provider', 'Fallback auth provider'),
          ]),
        ],
      },
    ],
    expectedFields: [
      'defaults.model',
      'defaults.thinking_level',
      'defaults.cwd',
      'defaults.tools[]',
      'defaults.agent_dir',
      'events_stream',
      'raw_events_stream',
      'iii_context',
      'terminal.executable',
      'terminal.args[]',
      'terminal.workspace_dir',
      'terminal.auto_install',
      'terminal.setup_workspace',
      'terminal.auth_provider',
    ],
  },
  {
    id: 'provider-xai',
    title: 'xAI provider',
    description: 'xAI’s server-side Agent Tools.',
    sections: [
      {
        title: 'Agent tools',
        fields: [
          toggle('tools_enabled', 'Enable Agent Tools', 'Lets xAI run search and code on its servers.'),
          stringList('tool_sources', 'Tool sources', undefined, {
            itemLabel: 'Tool',
            options: [
              choice('x_search', 'X search'),
              choice('web_search', 'Web search'),
              choice('code_interpreter', 'Code interpreter'),
              choice('collections_search', 'Collections search'),
            ],
          }),
        ],
      },
    ],
    expectedFields: ['tools_enabled', 'tool_sources[]'],
  },
  {
    id: 'slack',
    title: 'Slack',
    description: 'Connect a Slack bot to chats.',
    sections: [
      {
        title: 'Credentials',
        fields: [
          password('bot_token', 'Bot token', 'Required Slack xoxb token.'),
          password('user_token', 'User token', 'Optional xoxp token for message search.', { optional: true }),
          password('app_token', 'App token', 'Optional xapp token; enables Socket Mode.', { optional: true }),
          password('signing_secret', 'Signing secret', 'Needed to receive events over HTTP.', { optional: true }),
          text('public_base_url', 'Public engine URL', 'Where Slack sends events.', {
            optional: true,
          }),
        ],
      },
      {
        title: 'Access',
        fields: [
          text('default_channel', 'Default channel', 'Used when a message names no channel.', { optional: true }),
          stringList('allowed_channels', 'Allowed channels', 'Empty allows every channel.', {
            itemLabel: 'Channel ID',
          }),
          stringList('allowed_teams', 'Allowed teams', 'Empty allows every team.', { itemLabel: 'Team ID' }),
          toggle('require_mention', 'Require mention in channels', 'Direct messages always trigger.', {
            defaultValue: true,
          }),
          toggle('backfill_thread', 'Backfill thread context', undefined, { defaultValue: true }),
          number('backfill_max_messages', 'Maximum backfill messages', undefined, { min: 0 }),
        ],
      },
      {
        title: 'Harness defaults',
        fields: [
          object(
            'default_model',
            'Default model',
            [text('provider', 'Provider'), text('id', 'Model ID')],
            'Unset uses the first available model.',
            { optional: true, defaultValue: { provider: '', id: '' } },
          ),
          text('system_prompt', 'System prompt', undefined, { optional: true }),
          stringList('functions_allow', 'Allowed functions', undefined, { itemLabel: 'Function glob' }),
          number('timeout_ms', 'RPC timeout (ms)', undefined, { min: 1 }),
        ],
      },
    ],
    expectedFields: [
      'bot_token',
      'user_token',
      'app_token',
      'signing_secret',
      'public_base_url',
      'default_channel',
      'allowed_channels[]',
      'allowed_teams[]',
      'require_mention',
      'backfill_thread',
      'backfill_max_messages',
      'default_model.provider',
      'default_model.id',
      'system_prompt',
      'functions_allow[]',
      'timeout_ms',
    ],
  },
  {
    id: 'telegram-bot',
    title: 'Telegram bot',
    description: 'Connect a Telegram bot to chats.',
    sections: [
      {
        title: 'Bot',
        fields: [
          password('bot_token', 'Bot token', 'Required Telegram Bot API token.'),
          variant('updates', 'Receive updates by', [
            variantOption('polling', 'Long polling', { name: 'polling', config: { timeout_seconds: 50 } }, [
              number('config.timeout_seconds', 'Polling timeout (seconds)', undefined, { min: 1, max: 50 }),
            ]),
            variantOption('webhook', 'Webhook', { name: 'webhook', config: { base_url: '', secret: '' } }, [
              text('config.base_url', 'Public engine URL'),
              password('config.secret', 'Webhook secret', undefined, { optional: true }),
            ]),
          ]),
        ],
      },
      {
        title: 'Model and prompt',
        fields: [
          object(
            'default_model',
            'Default model',
            [text('provider', 'Provider'), text('id', 'Model ID')],
            'Unset shows the model picker on /start.',
            { optional: true, defaultValue: { provider: '', id: '' } },
          ),
          select('default_thinking_level', 'Thinking level', thinkingChoices, 'Unset uses the provider default.', {
            optional: true,
          }),
          text('system_prompt', 'System prompt', undefined, { optional: true }),
          select('system_prompt_mode', 'System prompt mode', [
            choice('override', 'Override'),
            choice('enrich', 'Enrich'),
          ]),
          select('channel_context', 'Telegram channel context', [choice('auto', 'Automatic'), choice('off', 'Off')]),
          stringList('functions_allow', 'Allowed functions', undefined, { itemLabel: 'Function glob' }),
        ],
      },
      {
        title: 'Chat and streaming',
        fields: [
          select('verbosity', 'Transcript verbosity', [
            choice('none', 'None'),
            choice('minimal', 'Minimal'),
            choice('high', 'High'),
            choice('debug', 'Debug'),
          ]),
          select('steering_mode', 'Mid-turn messages', [
            choice('steering', 'Steer current turn'),
            choice('fifo', 'Queue in order'),
          ]),
          object('streaming', 'Streaming', [
            select('transport', 'Transport', [
              choice('auto', 'Automatic'),
              choice('draft', 'Draft'),
              choice('edit', 'Edit'),
            ]),
            number('draft_id_seed', 'Draft ID seed', undefined, { step: 1 }),
            number('draft_throttle_ms', 'Draft throttle (ms)', undefined, { min: 0 }),
            number('create_settle_ms', 'Create settle window (ms)', undefined, { min: 0 }),
          ]),
          number('timeout_ms', 'RPC timeout (ms)', undefined, { min: 1 }),
        ],
      },
    ],
    expectedFields: [
      'bot_token',
      'updates.name',
      'updates.config.timeout_seconds',
      'updates.config.base_url',
      'updates.config.secret',
      'default_model.provider',
      'default_model.id',
      'verbosity',
      'default_thinking_level',
      'streaming.transport',
      'streaming.draft_id_seed',
      'streaming.draft_throttle_ms',
      'streaming.create_settle_ms',
      'steering_mode',
      'functions_allow[]',
      'system_prompt',
      'system_prompt_mode',
      'channel_context',
      'timeout_ms',
    ],
  },
]
