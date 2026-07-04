# graphrs/src

Library modules shared by all binaries. Code belongs here if it would be reused across `calrs`, `mailrs`, or any future binary.

## Modules

### `auth`
Token lifecycle — device-code login, token refresh, Keychain load/save. Nothing in the binaries should handle tokens directly; all auth goes through this module.

### `client`
`GraphClient` — async HTTP wrapper with Bearer auth against `https://graph.microsoft.com/v1.0`. Exposes `get`, `post`, and `get_bytes` (for downloading external content such as email images). If a new HTTP method is needed, add it here rather than constructing requests in a module or binary.

### `calendar`
Event types and API calls (`list_events`, `get_event`, `create_event`). Owns the Graph API request shape for calendar operations.

### `mail`
Message types, API calls, and the `get_message` download pipeline. Key behaviours:

- **Read-only:** `mail` currently has no send, reply, or forward commands. This is sufficient for personal use — the primary workflow is reading and searching. Write operations are a future consideration.
- **Download-to-/tmp pattern:** `get_message` writes to `/tmp/mail/<hash>/` and returns file paths. Message IDs are hashed (SHA-256, first 16 hex chars) to produce stable, filesystem-safe directory names.
- **HTML → markdown:** Mail bodies are converted from HTML to markdown using `htmd` before writing to `body.md`. This is acceptable because mail is read-only — there is no roundtrip upload, so lossiness doesn't matter. HTML would also be fine if this is ever revisited.
- **Inline attachments (CID):** HTML bodies reference inline images via `cid:` URIs. These are rewritten to local file paths before markdown conversion.
- **External images:** `src="https://..."` image URLs are downloaded and rewritten to local paths. Failures are logged as warnings and don't abort the command.
- **Item attachments:** Nested messages (e.g. forwarded emails as attachments) are handled recursively — each gets its own subdirectory with its own `body.md`.
