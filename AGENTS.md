# dagnabit

Keep this deliberately narrow: single-conductor task DAG bookkeeping and embedded
agent guidance. No worker execution, issue-tracker replacement, networking, Git
synchronization, or process authentication. The conductor has full control; other
processes may read and add tasks. Roles are workflow conventions.

Use prerequisite edges, never insertion order, to derive readiness. External tasks
are never dispatchable. Human-decision holds are not temporary failures or ordinary
external waiting. Preserve SQLite atomicity, read-only inspection, explicit project
selection, safe retries and Markdown inline/file/stdin parity.

Before shipping: cargo fmt --check; cargo clippy --locked --all-targets -- -D warnings;
cargo test --locked; cargo build --locked; python3 tests/cli.py.
Update GUIDE.md alongside command behavior. Keep examples generic and public-safe.
No private coordination state, credentials or internal notes belong here.

Release version must match Cargo.toml. Tagging vVERSION triggers GitHub Actions to
build/test/publish the Linux x86-64 musl binary and checksum manifest. Never replace
published assets with an untested local binary. Home Manager packaging is separate.
