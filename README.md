# graphrs

Rust CLI suite wrapping the Microsoft Graph API. Agent-first, minimal output, no destructive commands.

## Binaries

| Binary | What |
|---|---|
| `calrs` | Outlook calendar — list events, get event detail, create events |
| `mailrs` | Outlook mail — list inbox, search, read messages |

> **Note:** Cargo builds these as `cal` and `mail`, but both conflict with macOS system binaries. Install them as `calrs` and `mailrs`.

## Prerequisites

- [Rust toolchain](https://rustup.rs/) — `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`

## Build & Install

```bash
cargo build --release
cp target/release/cal ~/.local/bin/calrs
cp target/release/mail ~/.local/bin/mailrs
```

Make sure `~/.local/bin` is on your `PATH`.

## Auth

Both binaries use OAuth2 device-code flow against Azure AD. Tokens are stored in macOS Keychain — no plaintext files on disk.

Register an Azure app (public client, device-code flow enabled) and set `AZURE_CLIENT_ID` in your shell rc file. On first login you'll also need `AZURE_TENANT_ID`.

```bash
calrs login
mailrs login
```

You'll get a URL and a code. Open the URL in a browser, enter the code, and sign in with your Microsoft account. After that, commands work without re-authenticating (tokens auto-refresh, ~90 day lifetime).

## Quick Start

```bash
# Calendar
calrs list                          # today's events
calrs list --date 2026-06-27        # specific date
calrs get <event-id>                # full detail for one event

# Mail
mailrs list                         # inbox
mailrs search "query"               # search across folders
mailrs get <message-id>             # fetch message to /tmp/mail/
```
