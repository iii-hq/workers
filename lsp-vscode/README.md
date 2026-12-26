# iii Language Server - VS Code Extension

> **Deprecated:** this extension and the `lsp` worker it runs are no longer maintained and get no new releases. Published versions remain installable.

Autocompletion, hover documentation, and diagnostics for [iii engine](https://github.com/iii-hq/iii) function calls and observers.

The source directory and release tag namespace are `lsp-vscode`; the Marketplace/OpenVSX package name remains `iii-lsp` for continuity.

![iii LSP demo](https://raw.githubusercontent.com/iii-hq/workers/main/lsp-vscode/images/lsp.gif)

## Supported Languages

- TypeScript / TSX
- Python
- Rust

## Prerequisites

1. **lsp binary** - The extension downloads and installs the pinned `lsp/v0.1.3` binary on first activation.

   The binary is stored under VS Code's extension global storage directory and the absolute path is saved to `iii-lsp.serverPath` in global settings.

   To use a custom binary instead, set `iii-lsp.serverPath` to an existing executable path before activation.

2. **iii engine** running locally (default: `ws://127.0.0.1:49134`)

## Installation

After the extension is installed, open a supported TypeScript, TSX, Python, or Rust file to activate it. On first activation, the extension downloads the matching `lsp/v0.1.3` binary, verifies its SHA-256 checksum, installs it under extension global storage, and saves the installed path to `iii-lsp.serverPath`.

If automatic install fails, the extension warns and falls back to the configured `iii-lsp.serverPath` or `lsp` on `PATH`, with `iii-lsp` as a legacy PATH fallback.

### From source (development)

1. Install dependencies:

   ```bash
   cd lsp-vscode
   npm install
   ```

2. Open VS Code and install the extension locally:
   - Open the Command Palette (`Cmd+Shift+P`)
   - Run **Extensions: Install from Location...**
   - Select the `lsp-vscode` directory

### From VSIX package

1. Package the extension:

   ```bash
   cd lsp-vscode
   npm install
   npx @vscode/vsce package
   ```

2. Install the `.vsix` file:

   ```bash
   code --install-extension iii-lsp-*.vsix
   ```

### Local smoke test with Cursor

Build a local VSIX and install it in Cursor:

```bash
cd lsp-vscode
make build
cursor --install-extension iii-lsp.vsix --force
```

Open a supported file to activate the extension:

```bash
cursor ../lsp/src/main.rs
```

After activation, `iii-lsp.serverPath` should point to the downloaded binary in Cursor settings. To install the same VSIX in VS Code instead, replace `cursor` with `code`.

## Settings

| Setting | Default | Description |
|---------|---------|-------------|
| `iii-lsp.serverPath` | `""` (auto-filled after first activation) | Path to the installed or custom `lsp` binary |
| `iii-lsp.engineUrl` | `ws://127.0.0.1:49134` | WebSocket URL of the iii engine |

Configure via **Settings** > search "iii LSP", or in `settings.json`:

```json
{
  "iii-lsp.serverPath": "/path/to/lsp",
  "iii-lsp.engineUrl": "ws://127.0.0.1:49134"
}
```

## Features

- **Completions** - Function IDs and payload properties for `call`, observe sources and targets for `observe`, observer args from each function's `args_format`, and known values (stream names, topics, scopes, and the args of current observers)
- **Hover** - Function documentation with request/response/args JSON schemas, whether the function is private or observable, and its observers
- **Diagnostics** - Validates function IDs, required payload fields, observe sources and targets (unknown, not observable, private targets), observer args (required args, args a function does not take, cron expressions, HTTP methods), and flags the deprecated `trigger` alias of `call`
