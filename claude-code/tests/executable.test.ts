import { chmodSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { resolveClaudeExecutable } from '../src/executable.js';

describe('resolveClaudeExecutable', () => {
  const originalPath = process.env.PATH;

  beforeEach(() => {
    process.env.PATH = '';
  });

  afterEach(() => {
    process.env.PATH = originalPath;
  });

  it('returns the configured path untouched', () => {
    expect(resolveClaudeExecutable('/opt/claude')).toBe('/opt/claude');
  });

  it('finds an executable claude on PATH', () => {
    const dir = mkdtempSync(join(tmpdir(), 'claude-exe-'));
    const bin = join(dir, 'claude');
    writeFileSync(bin, '#!/bin/sh\n');
    chmodSync(bin, 0o755);
    process.env.PATH = dir;
    expect(resolveClaudeExecutable('')).toBe(bin);
  });

  it('returns empty when nothing is found', () => {
    expect(resolveClaudeExecutable('')).toBe('');
  });

  it('bridge skips vm lookup: no claude on PATH is not an error, and PATH is not read', () => {
    // A claude on PATH would be found without the bridge: with it, the worker
    // does not look, so a worker with no claude of its own starts the same.
    const dir = mkdtempSync(join(tmpdir(), 'claude-exe-'));
    const bin = join(dir, 'claude');
    writeFileSync(bin, '#!/bin/sh\n');
    chmodSync(bin, 0o755);
    process.env.PATH = dir;
    expect(resolveClaudeExecutable('', false)).toBe(bin);
    expect(() => resolveClaudeExecutable('', true)).not.toThrow();
    expect(resolveClaudeExecutable('', true)).toBe('');
    process.env.PATH = '';
    expect(resolveClaudeExecutable('', true)).toBe('');
    expect(resolveClaudeExecutable('/opt/claude', true)).toBe('/opt/claude');
  });
});
