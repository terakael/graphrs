# graphrs

Rust library + CLI suite wrapping the Microsoft Graph API. Agent-first, output minimalism, no destructive commands.

## Why CLIs, not MCP

MCP servers load all tool schemas upfront, bloating the context window before any work begins. CLIs expose the surface lazily via `--help` on demand — a ~100-token pointer in the agent's config is enough until a command is actually needed.

## Binary Naming

Binaries are built as `cal` and `mail` by Cargo but installed as `calrs` and `mailrs`. Both `cal` and `calendar` are macOS system binaries; `mail` similarly conflicts. Install by copying the release binary to your bin directory with the correct name.

## Output Contract

- All commands output JSON
- Every response returns the minimum fields needed for further tool calls
- `list` commands return thin output (IDs + key fields for identification); `get` commands return full detail
- This forces a two-step pattern: scan the list to identify the right item, then call `get` for what's needed

## Auth

- OAuth2 device-code flow against Azure AD
- Tokens stored in macOS Keychain via the `security` CLI — no plaintext files on disk
- `security` CLI is always available on macOS; no extra dependency needed
- Auto-refreshes on expiry; falls back to device-code flow if refresh fails (~90 day refresh token lifetime)
- Token lookup order: cached tenant_id → `AZURE_TENANT_ID` env var → error
- Client ID has a hardcoded default, overridable via `AZURE_CLIENT_ID`
- If cross-platform support is ever added, abstract into a token manager trait with platform backends (macOS Keychain, Linux `secret-tool`)

## Safety

No destructive commands. The CLI surface area defines what an agent can do — destructive operations are excluded from the binaries entirely, not guarded by prompts.

## Rules Subcommand

Not yet implemented. Both binaries should eventually expose a `rules` subcommand printing `~/.config/{tool}/rules.md` — user-managed, XDG path, no bundled defaults. Rules are personal and workspace-specific (default calendars, mail folders, etc.).

## Async

graphrs uses async reqwest + tokio. atlassianrs uses blocking reqwest. The Graph API is a cloud endpoint with no self-signed cert concerns, so async is appropriate here.
