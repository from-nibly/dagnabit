# dagnabit v0.1.1

- Completion and removal receipts now include cleanup guidance for conductor-managed tasks.
- The embedded closeout checklist explains how to reconcile associated workers, worktrees and remote resources, preserve unfinished work, and retain resources still needed by other tasks.
- Cleanup remains an explicitly authorized conductor action: dagnabit never stops workers or deletes worktrees itself.
- Regression coverage includes shared workers, absent worker references, external tasks, atomic batches and idempotent retries.

No database migration required. Existing v0.1.0 mutation receipts remain unchanged on replay.

Linux x86-64 musl binary built and tested in GitHub Actions. Verify the archive against SHA256SUMS.
