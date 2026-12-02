#!/usr/bin/env node
// Renders the provider-antigravity page for tests/ui.rs, shallowly: React builds plain element
// objects and its hooks do nothing, console-ui components are their names, and function
// components are called. The fake useState never loads a status, so a render's `status` is
// handed directly to every component that takes useStatus's `state`.
//   node render-page.mjs <page.js> '<[{ "slot": "card" | "form", "form"?, "status"? }]>'
// prints { registered, renders: [{ nodes, text }] }: the host elements of each render, in order
// (props without functions), and its text (string children and descriptions).
import { readFileSync } from 'node:fs';

const REACT = `export const createElement = (type, props, ...children) => ({ type, props: { ...props, children } });
export const useState = (value) => [value, () => {}];
export const useCallback = (fn) => fn;
export const useEffect = () => {};`;
const CONSOLE_UI = `export const SettingsField = 'SettingsField';
export const Badge = 'Badge';
export const ShadcnProgress = 'ShadcnProgress';`;
const url = (source) => `data:text/javascript;base64,${Buffer.from(source).toString('base64')}`;

// The console's import map resolves these bare imports; a data: module gets them as data: URLs.
const source = readFileSync(process.argv[2], 'utf8')
  .replace(`from 'react'`, `from ${JSON.stringify(url(REACT))}`)
  .replace(`from '@iii-dev/console-ui'`, `from ${JSON.stringify(url(CONSOLE_UI))}`);
const page = await import(url(source));

const registered = [];
const components = {};
const slot = (name) => ({
  register: (id, component) => {
    registered.push(`${name}:${id}:${typeof component}`);
    components[name] = component;
  },
});
page.default({ configForms: slot('configForms'), providerConfigForms: slot('providerConfigForms') });
page.default({ configForms: { register() {} } }); // an older console without the provider slot

function* elements(node, status) {
  if (Array.isArray(node)) for (const child of node) yield* elements(child, status);
  else if (typeof node?.type === 'function') {
    // useStatus's state, not a Step's `state` string.
    const takesState = status && typeof node.props.state === 'object';
    const props = takesState ? { ...node.props, state: { ...node.props.state, status } } : node.props;
    yield* elements(node.type(props), status);
  } else if (node && typeof node === 'object') {
    yield node;
    yield* elements(node.props.children, status);
  }
}

const textOf = (nodes) =>
  nodes
    .flatMap((node) => [node.props.description, node.props.children].flat(Infinity))
    .filter((part) => typeof part === 'string' || typeof part === 'number')
    .join(' ');

const renders = JSON.parse(process.argv[3]).map(({ slot: name, form, status }) => {
  const root = name === 'card' ? components.providerConfigForms() : components.configForms(form);
  const nodes = [...elements(root, status)];
  const plain = nodes.map((node) => ({
    type: node.type ?? null,
    props: { ...node.props, children: [node.props.children].flat(Infinity).filter((child) => typeof child !== 'object') },
  }));
  return { nodes: plain, text: textOf(nodes) };
});
process.stdout.write(JSON.stringify({ registered, renders }));
