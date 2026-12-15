# dagnabit v0.1.3

- Mermaid now flows top-down with green completed, yellow running, white pending conductor and blue unfinished external nodes. Completed external work is green.
- Dark text, explicit status labels, separate ID/title/status lines and wrapped long titles improve readability. Human-decision holds use a red outline without changing the underlying fill.
- Removed tasks are hidden by default in Mermaid. Use `graph --format mermaid --include-removed` for dashed gray historical nodes/edges. JSON graph snapshots still include all tasks.

No database migration required. Linux x86-64 musl binary built and tested in GitHub Actions. Verify archives against SHA256SUMS.
