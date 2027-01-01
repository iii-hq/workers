#!/usr/bin/env node

// One ES module, and beside it the WebAssembly file 1Password's SDK loads from
// its own folder.
import { copyFile, mkdir, readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { build } from 'esbuild';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const bundleDir = join(root, 'dist', 'bundle');

const packageJsonRequire =
  /createRequire\(\s*import\.meta\.url\s*\)\s*\(\s*["']\.\.\/package\.json["']\s*\)/g;

// iii-sdk reads its version from ../package.json, which is not there next to the bundle.
const inlinePackageJson = {
  name: 'inline-sdk-package-json',
  setup(builder) {
    builder.onLoad({ filter: /iii-sdk[\\/]dist[\\/]index\.mjs$/ }, async (args) => {
      const [source, pkg] = await Promise.all([
        readFile(args.path, 'utf8'),
        readFile(join(root, 'node_modules', 'iii-sdk', 'package.json'), 'utf8'),
      ]);
      const contents = source.replace(
        packageJsonRequire,
        JSON.stringify({ version: JSON.parse(pkg).version }),
      );
      if (contents === source) throw new Error('iii-sdk no longer reads its version this way');
      return { contents, loader: 'js' };
    });
  },
};

await mkdir(bundleDir, { recursive: true });
await build({
  entryPoints: [join(root, 'src', 'index.ts')],
  outfile: join(bundleDir, 'index.mjs'),
  bundle: true,
  platform: 'node',
  target: 'node22',
  format: 'esm',
  banner: {
    js: "import{createRequire as __iiiCR}from'node:module';const require=__iiiCR(import.meta.url);const __dirname=import.meta.dirname;",
  },
  plugins: [inlinePackageJson],
  logLevel: 'info',
});

// @1password/sdk-core is a dependency of the SDK, not of this worker.
const sdk = createRequire(createRequire(import.meta.url).resolve('@1password/sdk'));
await copyFile(
  join(dirname(sdk.resolve('@1password/sdk-core')), 'core_bg.wasm'),
  join(bundleDir, 'core_bg.wasm'),
);
