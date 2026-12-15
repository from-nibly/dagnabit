# dagnabit v0.1.4

- Add `graph --format mermaid --outstanding-only`: pending/running tasks plus direct prerequisites, including completed context but not older completed ancestors.
- Add repeatable `--exclude ID` diagram filters. Hide selected nodes and prune upstream branches used only by excluded work, retaining shared prerequisites and original non-excluded endpoints. Excluding an intermediate node cuts its upstream path without inventing replacement edges.
- Filters compose, are read-only, and never change task readiness or satisfy hidden prerequisites. JSON snapshots remain unfiltered; `--json` wraps the filtered Mermaid diagram with revision metadata.

Includes v0.1.3's top-down status colors, wrapped labels, human-decision outlines and historical-node toggle for installations upgrading from v0.1.2.

No database migration required. Linux x86-64 musl binary built/tested in GitHub Actions; verify archives against SHA256SUMS.
