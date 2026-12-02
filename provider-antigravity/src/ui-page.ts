/**
 * The ADE setup screen, as served: plain ESM in a string. `react` and `@iii-dev/console-ui`
 * resolve through the console's import map, so the worker keeps running TypeScript with no build
 * step, and `deploy: bundle` ships the page inside this module. ui.ts prepends `const CONFIG_ID`
 * and `const INSTALL_COMMAND`.
 *
 * shortcut: hand-written ESM skips buildWorkerUi's scope, token and lint checks (ui.test.ts checks
 * the CSS scope); move to ui/page.tsx + buildWorkerUi if the page grows or needs a terminal.
 *
 * No backticks and no dollar-brace inside: these are String.raw template literals.
 */

export const PAGE_JS = `
import * as React from 'react';
import * as ui from '@iii-dev/console-ui';

const h = React.createElement;
const STATUS_FN = 'provider::antigravity::status';
const REFRESH_FN = 'provider::antigravity::refresh_models';
const POLL_MS = 5000;
const SOURCE = { setting: 'saved path', env: 'AGY_BIN', home: '~/.local/bin', path: 'PATH' };
const INSTALL_DOCS = 'https://antigravity.google/docs/getting-started?tab=cli';
const SIGN_IN_DOCS = 'https://antigravity.google/docs/install?tab=cli';
const MARK = { done: ['ok', 'Done'], todo: ['warn', 'To do'], waiting: ['default', 'Waiting'] };

function errorText(error) {
  if (error && typeof error.message === 'string') return error.message;
  try {
    return JSON.stringify(error);
  } catch (_) {
    return String(error);
  }
}

function record(value) {
  return value && typeof value === 'object' && !Array.isArray(value) ? value : {};
}

function Value({ children }) {
  return h('span', { className: 'provider-antigravity-value' }, children);
}

function Link({ href, children }) {
  return h('a', { href, target: '_blank', rel: 'noopener noreferrer', className: 'provider-antigravity-link' }, children);
}

// The screen only shows commands; a person runs them in a terminal on the worker's machine.
function Command({ text }) {
  const [copied, setCopied] = React.useState(null);
  React.useEffect(() => {
    if (!copied) return undefined;
    const timer = setTimeout(() => setCopied(null), 3000);
    return () => clearTimeout(timer);
  }, [copied]);
  // navigator.clipboard is missing outside a secure context (the ADE over plain http): the command stays selectable.
  const copy = () =>
    Promise.resolve()
      .then(() => navigator.clipboard.writeText(text))
      .then(
        () => setCopied('Copied'),
        () => setCopied('Select to copy'),
      );
  return h(
    'div',
    { className: 'provider-antigravity-command-row' },
    h('code', { className: 'provider-antigravity-command' }, text),
    h(ui.Button, { type: 'button', size: 'sm', variant: 'secondary', onClick: () => void copy() }, copied || 'Copy'),
  );
}

// Polls while the screen is open and visible, so a saved path or a finished sign-in shows up by itself.
function useStatus(host, withModels) {
  const [status, setStatus] = React.useState(null);
  const [error, setError] = React.useState(null);
  const [models, setModels] = React.useState(null);
  const [checking, setChecking] = React.useState(false);
  const [notice, setNotice] = React.useState(null);
  const load = React.useCallback(
    () =>
      host.iii.call(STATUS_FN, {}, { timeoutMs: 10000 }).then(
        (next) => {
          setStatus(record(next));
          setError(null);
        },
        (failure) => setError(errorText(failure)),
      ),
    [host],
  );
  const loadModels = React.useCallback(
    () =>
      withModels
        ? host.iii.call('router::models::list', { provider: 'antigravity' }, { timeoutMs: 10000 }).then(
            (next) => setModels(Array.isArray(record(next).models) ? next.models : []),
            () => setModels(null),
          )
        : Promise.resolve(),
    [host, withModels],
  );
  React.useEffect(() => {
    load();
    loadModels();
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') load();
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [load, loadModels]);
  // Check again re-runs agy models and re-registers the catalog, then reads everything back.
  const check = async () => {
    setChecking(true);
    setNotice(null);
    try {
      await host.iii.call(REFRESH_FN, {}, { timeoutMs: 45000 });
    } catch (failure) {
      setNotice('Check again failed: ' + errorText(failure));
    }
    await Promise.all([load(), loadModels()]);
    setChecking(false);
  };
  return { status, error, models, checking, notice, load, check };
}

function Step({ n, title, state, children }) {
  const [variant, label] = MARK[state];
  return h(
    'li',
    { className: 'provider-antigravity-step', 'data-state': state },
    h(
      'div',
      { className: 'provider-antigravity-step-head' },
      h('span', { className: 'provider-antigravity-step-title' }, n + '. ' + title),
      h(ui.Badge, { variant }, label),
    ),
    ...(Array.isArray(children) ? children : [children]),
  );
}

function InstallStep({ status, pathHint }) {
  const binary = record(status.binary);
  if (!binary.error) {
    const where = [binary.path, SOURCE[binary.source], binary.version && 'agy ' + binary.version];
    return h(Step, { n: 1, title: 'Install the Antigravity CLI', state: 'done' }, h(Value, null, where.filter(Boolean).join(' · ')));
  }
  return h(
    Step,
    { n: 1, title: 'Install the Antigravity CLI', state: 'todo' },
    h('p', null, 'The Antigravity CLI (agy) is not installed on ' + status.host + ', or not where this worker looks (' + binary.error + '). Install it there (macOS or Linux):'),
    h(Command, { text: INSTALL_COMMAND }),
    h(
      'p',
      null,
      'It installs agy to ~/.local/bin/agy, where this worker finds it; agy --version confirms it. Installed somewhere else? Set its path ' +
        pathHint +
        '. ',
      h(Link, { href: INSTALL_DOCS }, 'Install docs'),
    ),
  );
}

function SignInStep({ status }) {
  const title = 'Sign in';
  if (record(status.binary).error) return h(Step, { n: 2, title, state: 'waiting' }, h('p', null, 'Install the CLI first.'));
  if (status.signed_in === true) {
    const credentials = record(status.credentials);
    const found = [
      credentials.token_file && 'Google sign-in token',
      credentials.api_key && 'Gemini API key',
      credentials.adc && 'Application Default Credentials',
    ].filter(Boolean);
    return h(Step, { n: 2, title, state: 'done' }, h(Value, null, found.length ? 'Signed in · ' + found.join(', ') : 'Signed in'));
  }
  // What agy itself said, from whichever outcome signedIn() trusted: the sign-in regex can be wrong.
  const models = record(status.models);
  const last = record(status.last_turn_error);
  const said =
    status.signed_in === false
      ? last.kind === 'auth_expired' && last.at >= (models.listed_at || 0)
        ? last.message
        : models.error
      : null;
  return h(
    Step,
    { n: 2, title, state: 'todo' },
    h(
      'p',
      null,
      (status.signed_in === false ? 'agy is not signed in on ' : 'agy has not confirmed a sign-in on ') +
        status.host +
        '. In a terminal on that machine, run:',
    ),
    h(Command, { text: record(status.login).command }),
    h(
      'p',
      null,
      'It signs you in with your Google account. Over SSH, with no browser on that machine, it prints a URL instead: open it in your own browser, sign in, and paste the code it gives you back into the terminal. Then press Check again.',
    ),
    said ? h('p', { className: 'provider-antigravity-note' }, 'Last error: ' + said) : null,
    h(
      'p',
      { className: 'provider-antigravity-note' },
      'Other ways in: a Gemini API key (set "modelProvider": "gemini" in ~/.gemini/antigravity-cli/settings.json and GEMINI_API_KEY in the environment the worker runs in, then restart the worker), or Application Default Credentials (gcloud auth application-default login --project <PROJECT>, then AGY_ADC_AUTH=true in the environment the worker runs in, then restart the worker). ',
      h(Link, { href: SIGN_IN_DOCS }, 'Sign-in docs'),
    ),
  );
}

function ModelsStep({ status }) {
  const title = 'Models available';
  const models = record(status.models);
  if (record(status.binary).error || status.signed_in === false) {
    return h(Step, { n: 3, title, state: 'waiting' }, h('p', null, 'Finish the steps above.'));
  }
  const last = status.last_turn_error ? record(status.last_turn_error) : null;
  const lastError = last
    ? h('p', { className: 'provider-antigravity-note' }, 'Last turn failed (' + last.kind + ', ' + new Date(last.at).toLocaleTimeString() + '): ' + last.message)
    : null;
  if (!models.error && models.listed_at != null && status.registered === true) {
    return h(Step, { n: 3, title, state: 'done' }, h(Value, null, models.count + ' models in the model picker'), lastError);
  }
  const problem =
    models.error ||
    (last && last.message) ||
    (models.listed_at == null ? 'Not listed yet: press Check again.' : 'Not registered with llm-router yet; it retries by itself.');
  return h(Step, { n: 3, title, state: 'todo' }, h('p', null, problem), models.error ? lastError : null);
}

// The same checklist on both surfaces; pathHint says where the agy path setting is from here.
function SetupGuide({ state, pathHint }) {
  const { status, error, checking } = state;
  if (error) {
    return h(ui.StatusPanel, {
      variant: 'alert',
      headline: 'Could not read the Antigravity status',
      detail: error,
      action: h(ui.Button, { type: 'button', size: 'sm', variant: 'secondary', onClick: () => void state.load() }, 'Retry'),
    });
  }
  if (!status) return h(ui.StatusPanel, { variant: 'info', headline: 'Checking agy…' });
  return h(
    ui.SettingsSection,
    {
      title: 'Setup',
      description: 'Run these on ' + status.host + ', the machine where provider-antigravity runs.',
      action: h(
        ui.Button,
        { type: 'button', size: 'sm', variant: 'secondary', disabled: checking, onClick: () => void state.check() },
        checking ? 'Checking…' : 'Check again',
      ),
    },
    h(
      'ol',
      { className: 'provider-antigravity-steps' },
      h(InstallStep, { status, pathHint }),
      h(SignInStep, { status }),
      h(ModelsStep, { status }),
    ),
  );
}

function BinarySection({ form, status }) {
  const value = record(form.value);
  const agyBin = typeof value.agy_bin === 'string' ? value.agy_bin : '';
  const binary = status ? record(status.binary) : null;
  return h(
    ui.SettingsSection,
    { title: 'Advanced', description: 'Optional: only needed when agy is installed somewhere other than ~/.local/bin or PATH.' },
    h(
      ui.SettingsList,
      null,
      h(ui.SettingsField, {
        // The ADE's pathToDomId(['agy_bin']): Settings search hits and field deep links focus this id.
        id: 'configuration-field-agy_bin',
        field: 'agy_bin',
        label: 'agy path (optional)',
        description: 'Absolute path. Leave empty to use AGY_BIN, then ~/.local/bin/agy, then agy on PATH. Applies on Save, no restart.',
        error: form.errors ? form.errors.get('/agy_bin') : undefined,
        controlSize: 'full',
        renderControl: (control) =>
          h(ui.Input, {
            ...control,
            value: agyBin,
            onChange: (next) => form.onChange({ ...value, agy_bin: next }),
            placeholder: binary ? binary.path : '',
            spellCheck: false,
            autoComplete: 'off',
          }),
      }),
    ),
  );
}

function ModelsSection({ models }) {
  return h(
    ui.SettingsSection,
    { title: 'Models', description: models ? models.length + ' in the model picker' : 'Model list unavailable' },
    models && models.length > 0
      ? h(
          ui.SettingsList,
          null,
          models.map((entry) => {
            const model = record(entry);
            const efforts = Array.isArray(model.reasoning_efforts)
              ? model.reasoning_efforts.map((effort) => record(effort).effort).filter(Boolean).join(', ')
              : '';
            return h(ui.SettingsRow, {
              key: model.id,
              label: model.display_name || model.id,
              description: model.id,
              control: h(Value, null, [efforts, model.supports_vision ? 'images' : 'text only'].filter(Boolean).join(' · ')),
            });
          }),
        )
      : null,
  );
}

function Notice({ text }) {
  return text ? h('p', { role: 'status', className: 'provider-antigravity-note' }, text) : null;
}

// Global Settings: the host owns the draft, validation and Save; this form edits agy_bin.
function SettingsForm({ host, form }) {
  const state = useStatus(host, true);
  return h(
    'div',
    { className: 'provider-antigravity-form' },
    h(SetupGuide, { state, pathHint: 'in the agy path field below' }),
    h(Notice, { text: state.notice }),
    h(BinarySection, { form, status: state.status }),
    h(ModelsSection, { models: state.models }),
  );
}

// Manage models > Configure: read-only, never calls onChange, so the host's Save stays disabled.
function ProviderCard({ host }) {
  const state = useStatus(host, false);
  const openSettings = () => {
    window.location.hash = '#/configuration/workers/' + encodeURIComponent(CONFIG_ID);
  };
  return h(
    'div',
    { className: 'provider-antigravity-form' },
    h(SetupGuide, { state, pathHint: 'in Settings > Antigravity' }),
    h(Notice, { text: state.notice }),
    h('div', null, h(ui.Button, { type: 'button', size: 'sm', variant: 'secondary', onClick: openSettings }, 'Open Antigravity settings')),
  );
}

export default function setup(host) {
  host.configForms.register('provider-antigravity', (form) => h(SettingsForm, { host, form }));
  // Absent on older consoles.
  if (host.providerConfigForms) host.providerConfigForms.register('antigravity', () => h(ProviderCard, { host }));
}
`

export const STYLES_CSS = `
[data-iii-ui="provider-antigravity"] .provider-antigravity-form {
  display: flex;
  flex-direction: column;
  gap: 20px;
  min-width: 0;
  color: var(--color-ink);
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-value {
  color: var(--color-ink-faint);
  overflow-wrap: anywhere;
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-steps {
  display: flex;
  flex-direction: column;
  margin: 0;
  padding: 0;
  list-style: none;
  border: 1px solid var(--color-rule);
  border-radius: var(--radius-md);
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-step {
  display: flex;
  flex-direction: column;
  gap: 8px;
  min-width: 0;
  padding: 12px 14px;
  font-size: 13px;
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-step + .provider-antigravity-step {
  border-top: 1px solid var(--color-rule);
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-step[data-state="waiting"] {
  color: var(--color-ink-faint);
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-step p {
  margin: 0;
  overflow-wrap: anywhere;
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-step-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-step-title {
  font-weight: 600;
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-command-row {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-command {
  display: block;
  flex: 1;
  min-width: 0;
  padding: 6px 8px;
  border-radius: var(--radius-sm);
  background: var(--color-surface);
  color: var(--color-ink);
  font-family: var(--font-mono, monospace);
  font-size: 12px;
  overflow-wrap: anywhere;
  user-select: all;
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-link {
  color: var(--color-accent);
  text-decoration: underline;
}

[data-iii-ui="provider-antigravity"] .provider-antigravity-note {
  margin: 0;
  font-size: 13px;
  color: var(--color-ink-faint);
}
`
