# dagnabit

A deliberately narrow, Rust-based task DAG for a single conductor coordinating
parallel work. Local SQLite, progressive CLI help, and embedded conductor guidance.
Not an issue tracker, worker launcher, distributed scheduler, or approval system.
MIT licensed.

## Get started

Download a versioned Linux x86-64 musl archive from
[Releases](https://github.com/from-nibly/dagnabit/releases), verify it against
`SHA256SUMS`, and extract the binary. The statically linked binary includes SQLite.
Home Manager consumers can pin the release URL and Nix hash; no Rust build is
required during activation. No installer modifies your agent instructions.

```zsh
dagnabit --help
dagnabit guide conductor
mkdir -p ~/.local/state/conductor/example
chmod 700 ~/.local/state/conductor/example
export DAGNABIT_DB="$HOME/.local/state/conductor/example/tasks.db"
dagnabit init --project example --repo "$PWD"
dagnabit task add --id api --title 'Stabilize API' \
  --description 'Agree the interface' --acceptance 'Interface reviewed'
dagnabit task add --id client --title 'Implement client' --after api \
  --description 'Use the agreed API' --acceptance 'Client tests pass'
dagnabit ready
dagnabit task start --id api --worker session-123
dagnabit task done --id api --evidence 'Interface reviewed; evidence: ...'
```

Completion reports newly ready work. Completion/removal receipts also include
`cleanup_guidance` for conductor-managed tasks: reconcile associated workers and
worktrees, retain shared/unfinished resources, and clean up only with existing
authority through the supported runtime/repository procedures. Dagnabit never
stops workers or deletes worktrees itself. See the embedded guide's closeout checklist.

Tasks declare prerequisites through repeatable
`--after` flags; insertion order never creates dependencies. Use separate nodes at
meaningful milestone handoffs to avoid serializing an entire ticket unnecessarily.
The optional `worker` identifies the worker doing the work, not an owner/permission.

`task block` records a Markdown human-decision hold. Investigate temporary failures
before escalating. Outside work uses `--execution external --source URL`; it never
appears as dispatchable work. When it is the last prerequisite, output tells the
conductor to refresh linked sources and, if inconclusive, ask the user for updates.

Markdown accepts inline text, `--description-file PATH`, or
`--description-file -` for explicit stdin. Acceptance, evidence and decisions use
the same convention. Contents live in SQLite, not the input files.

## Discovery and machine interface

Output is JSON (`--json` is also accepted), except explicit raw Mermaid export. A bare invocation with a selected
database is a read-only dashboard. Without a database, it returns setup guidance.
Use `task --help`, `dep --help`, `guide conductor`, `guide dependencies`, or
`guide human-blocks`. Guide topics currently return the complete compact guide.

Read commands: status, ready, graph, decisions, task show ID, explain ID, history.
Task mutation IDs use `--id ID`; task show and explain use positional IDs.
Graph is the full JSON snapshot; history returns the last 100 mutations.
`dagnabit graph --format mermaid` emits a raw Mermaid flowchart with prerequisite
arrows, titles, task states, human holds and external markers. Add `--json` to get
the diagram in `result` alongside project/revision metadata. This read-only export
escapes label punctuation and never launches a viewer. Mermaid flows top-down, with
green done, yellow running, white pending conductor and blue unfinished external
nodes. Done overrides external coloring; human-decision holds have red outlines.
Dark text and explicit status labels complement color; long titles wrap.
Removed tasks are hidden unless --include-removed is set (JSON remains unchanged).
Add --outstanding-only to show pending/running tasks and their immediate
prerequisites, including completed prerequisites but not their older completed
ancestors. This Mermaid-only filter cannot be combined with --include-removed.
Repeat --exclude ID to hide nodes and prune prerequisite branches used only by
excluded work; shared prerequisites stay. Original non-excluded endpoints remain,
including independent tasks. Excluding an intermediate node cuts its upstream
path without reconnecting edges or changing the downstream task's real readiness.
This composes with --outstanding-only and never edits the database.
Save it to a `.mmd` file or put it in a Mermaid Markdown fence to render it.
See [GUIDE.md](GUIDE.md) for safe graph edits, atomic batches and recovery.

Errors exit nonzero. Successful envelopes include schema_version and revision.
Mutation receipts contain the changed tasks, readiness deltas and current status.
Use --expect-revision for optimistic concurrency and --request-id for safe retries.
Request IDs are scoped to a database; replay requires identical parsed arguments
and Markdown contents. JSON escapes terminal control characters; task text is data.

## Storage and boundaries

One conductor changes statuses/edits existing tasks. Other local processes read
and add tasks. This convention is not enforced by process identity; same-user
processes with file access are trusted. The CLI never executes task descriptions,
contacts GitHub, assigns outside humans, or launches workers.

SQLite WAL allows simultaneous readers and serialized writes, with bounded lock
waiting (default 5 seconds). This is not a durable FIFO job queue. Use only a local
filesystem with callers on one host. Use `backup NEW_PATH`, not a copy of just the
live database. Restrict the state directory to its owner and keep sensitive content
out. Read commands never initialize or migrate databases.

For a small conductor graph, the task graph is stored as one JSON document in
SQLite alongside project metadata and append-only mutation receipts. This keeps
graph validation/updates atomic and simple; it is deliberately not designed for
large issue-tracker workloads. Schema version 1 rejects other database versions.
History contains submitted Markdown, including resolved decision explanations.

## Development and release

Requires Rust 1.95.0, a C compiler (bundled SQLite), and Python 3 for CLI tests.

```zsh
cargo build --locked
cargo test --locked
python3 tests/cli.py
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

Dependencies are locked in Cargo.lock. Chainguard Libraries documentation was
consulted when selecting sourcing; a Rust/Cargo configuration was not established,
so this repository uses the standard crates.io source. No credentials are stored.

GitHub Actions tests pushes/PRs. A matching `v<package-version>` tag tests and builds
a Linux x86-64 musl binary, tests that exact binary, and publishes an archive plus
SHA256SUMS. Release binaries are built in Actions, not uploaded from a developer's
machine. Checksums establish integrity against the release, not independent
publisher authentication. Existing release assets are not overwritten by retries.

## Prior art

[Beads](https://github.com/steveyegge/beads) and
[Beads Rust](https://github.com/Dicklesworthstone/beads_rust) informed dependency and
ready-work discovery. Dagnabit deliberately omits their general tracker/sync scope.
AXI-style CLIs informed progressive help and contextual next steps.
