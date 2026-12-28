# Changelog

## [Unreleased]

- Agent usage contract: MCP server `instructions`, `help` (`## When to use`) and tool descriptions
  now state when to claim (BEFORE editing/deploying/binding/touching a device or db), renew before
  the TTL expires, and release in a `finally`; new `AGENT-USAGE.md` (delimited block) for always-on
  global instructions; `INSTALL.md` prompt and manual steps install it, offboarding removes it.

## [0.1.0] — 2026-12-26

- Initial release: SQLite-backed claim & lease broker with TTLs, exclusive/shared modes,
  renew/release/who/list/await_claim tools, REST API, OpenAPI + `x-mcp-tools`, CLI,
  hardened container.
