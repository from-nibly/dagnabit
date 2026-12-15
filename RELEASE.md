# dagnabit v0.1.2

- Add read-only `graph --format mermaid` export with prerequisite-to-dependent arrows and task/state labels, including external work and human-decision holds.
- Raw Mermaid is directly usable in .mmd files; `--json` retains the project/revision envelope with the diagram in `result`.
- Existing JSON graph output remains the default. Removed tasks remain visible as historical nodes.
- Internal node IDs and escaped labels prevent task punctuation from becoming diagram syntax. No renderer, network calls or automatic viewer launch.

No database migration required. Linux x86-64 musl binary built and tested in GitHub Actions; verify the archive against SHA256SUMS.
