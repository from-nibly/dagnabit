Initial conductor-focused release.

- Explicit task prerequisites, derived readiness and transactional graph edits.
- Single-conductor status control, optional worker references, and external dependencies.
- Markdown human-decision holds and observations, with inline/file/stdin inputs.
- Embedded workflow guidance, readiness deltas, JSON output, revision guards and idempotent retries.
- SQLite WAL, bounded write waiting, mutation history and consistent backups.

Linux x86-64 musl binary, built and tested in GitHub Actions. Verify the archive
against SHA256SUMS. No worker execution, network polling or tracker mutations.

Workflow roles are conventions, not per-process access controls. Database access
requires one host/local filesystem. This is an initial release: back up project
state before upgrading; no automatic schema migration is performed.
