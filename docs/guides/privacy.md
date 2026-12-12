# Secret Scrubbing & Privacy

Tell-Tail (`tt`) runs 100% locally. There is no account, no hosted dashboard, no background cloud relay, and zero telemetry.

## Zero phone-home (verified in CI)

- **No outbound calls from `tt`:** The `tt` binary never phones home, checks for updates in the background, or transmits diagnostics.
- **No TLS or outbound HTTP client crates:** Tell-Tail links zero TLS stacks (`rustls`, `native-tls`, `openssl`) and zero outbound HTTP or analytics SDKs. CI enforces this on every commit via `scripts/check_no_phone_home.py` against `Cargo.toml` and `Cargo.lock`.
- **Website edge counters (`tell-tail.dev` only):** The public documentation and installer site counts aggregate `GET` requests to allowlisted public routes (`/`, `/install.sh`, `/privacy`, `/docs/*`) at the Cloudflare edge (`site/worker.mjs`) with zero cookies, zero client-side analytics scripts, zero query-string capture, and zero IP address or `User-Agent` storage.

## Scrub, don't amputate

Rather than hiding shell commands, diffs, or MCP arguments (making failures impossible to debug), Tell-Tail captures real diagnostic payloads and runs a **deterministic linear-time 6-stage secret scrubber** (`src/scrub.rs`) **before any byte hits SQLite, FTS5, IPC, or your clipboard**:

1. **PEM private keys:** Redacts `-----BEGIN ... PRIVATE KEY-----` blocks (including truncated keys to EOF) while preserving public `-----BEGIN CERTIFICATE-----` blocks.
2. **URL credentials:** Redacts passwords inside `scheme://user:password@host` while keeping hostnames, ports, and query paths readable.
3. **Authorization headers:** Redacts `Bearer`, `Basic`, and `Token` values (`[REDACTED:auth_header]`), plus full `Authorization:` header values (`ApiKey`, `Bot`, `AWS4-HMAC-SHA256`, etc.).
4. **Sensitive key/value assignments, cookies & CLI flags:** Redacts values of sensitive keys (`api_key`, `secret`, `password`, `token`, `database_url`, `aws_secret_access_key`, `x-api-key`, `cookie`, `set-cookie`, etc.) across shell assignments, space-separated `--password`/`--api-key` CLI flags, `curl -u user:pass`, JSON, and YAML—while preserving `$ENV_VAR` references, Unix file paths, and `pwd=...`.
5. **38 known token prefixes:** Catches OpenAI (`sk-proj-`), Anthropic (`sk-ant-`), GitHub (`ghp_`, `github_pat_`), Stripe (`sk_live_`, `whsec_`), AWS (`AKIA`, `ASIA`), Google (`AIza`), Slack (`xox*`), Supabase (`sbp_`, `sb_secret_`), SendGrid (`SG.`), JWTs (`eyJ...`), Hugging Face (`hf_`), npm, PyPI, GitLab, Databricks, Square, Shopify, and Replicate tokens.
6. **Shannon high-entropy detector:** Redacts unprefixed random 28–256 char mixed-case/digit secrets (`H >= 4.0`, including Base64 with `/`) while deliberately skipping hex Git SHAs, UUIDs, URLs, and filesystem paths.

## Storage & retention

- **Location:** `~/Library/Application Support/tell-tail-v2/events.sqlite3` on macOS (`$XDG_DATA_HOME/tell-tail-v2/events.sqlite3` on Linux), overrideable via `TT_DATA_DIR`.
- **Permissions:** Data directory `0700`; SQLite DB and UDS socket `0600` (owner-only).
- **Retention:** Automatic 7-day and 256 MiB freelist-driven incremental-vacuum cap (pruned periodically on the writer).
- **Zero-disk mode:** Pass `--ephemeral` to `tt watch` or `tt tail` (default for `tt demo`) to keep everything in `:memory:` SQLite.
- **Complete purge:** Run `tt uninstall --purge` to remove optional hooks, the SQLite archive, and the UDS socket.
