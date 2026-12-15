use clap::{Args, Parser, Subcommand};
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, String>;
#[derive(Parser, Debug)]
#[command(
    version,
    about = "Conductor-specific task DAG. Start with `dagnabit guide conductor`."
)]
struct Cli {
    /// Explicit shared database path. No project is selected implicitly.
    #[arg(long, env = "DAGNABIT_DB", global = true)]
    db: Option<PathBuf>,
    /// Machine-readable output (also the default); Markdown is returned as data.
    #[arg(long, global = true)]
    json: bool,
    /// Reject a mutation if the graph has changed.
    #[arg(long, global = true)]
    expect_revision: Option<u64>,
    /// Deduplicate a retried mutation; reuse only for the identical request.
    #[arg(long, global = true)]
    request_id: Option<String>,
    #[arg(long, default_value_t = 5000, global = true)]
    busy_timeout_ms: u64,
    #[command(subcommand)]
    command: Option<Command>,
}
#[derive(Subcommand, Debug)]
// Parsed once at startup; boxing CLI variants adds no useful memory savings here.
#[allow(clippy::large_enum_variant)]
enum Command {
    Init {
        #[arg(long)]
        project: String,
        #[arg(long)]
        repo: PathBuf,
    },
    Guide {
        #[arg(default_value = "conductor")]
        topic: String,
    },
    Status,
    Ready,
    /// Export a read-only graph snapshot. Mermaid is raw text unless --json is set.
    Graph {
        #[arg(long, value_enum, default_value_t = GraphFormat::Json)]
        format: GraphFormat,
        /// Include historical removed nodes in Mermaid output (JSON always includes them).
        #[arg(long)]
        include_removed: bool,
        /// Show unfinished tasks and their direct prerequisites in Mermaid output.
        #[arg(long, conflicts_with = "include_removed")]
        outstanding_only: bool,
        /// Hide a node and prerequisite branches needed only by excluded work (repeatable).
        #[arg(long)]
        exclude: Vec<String>,
    },
    Decisions,
    History,
    Explain {
        id: String,
    },
    Task {
        #[command(subcommand)]
        action: TaskCommand,
    },
    Dep {
        #[command(subcommand)]
        action: DepCommand,
    },
    /// Apply an array of task/dep command argument arrays atomically.
    Batch {
        #[arg(long)]
        file: PathBuf,
    },
    /// Write a consistent SQLite backup to a new path.
    Backup {
        destination: PathBuf,
    },
}
#[derive(clap::ValueEnum, Clone, Debug, PartialEq)]
enum GraphFormat {
    Json,
    Mermaid,
}

#[derive(Subcommand, Debug)]
enum TaskCommand {
    Add(TaskArgs),
    Update(TaskArgs),
    Show { id: String },
    Start(TaskArgs),
    Done(TaskArgs),
    Block(TaskArgs),
    Unblock(TaskArgs),
    Observe(TaskArgs),
    Remove(TaskArgs),
    Reopen(TaskArgs),
}
#[derive(Args, Debug)]
struct TaskArgs {
    #[arg(long)]
    id: String,
    #[arg(long)]
    title: Option<String>,
    #[arg(long, value_parser = ["conductor", "external"])]
    execution: Option<String>,
    #[arg(long)]
    worker: Option<String>,
    #[arg(long)]
    external_party: Option<String>,
    #[arg(long)]
    after: Vec<String>,
    #[arg(long)]
    source: Vec<String>,
    #[arg(long)]
    description: Option<String>,
    #[arg(long, conflicts_with = "description")]
    description_file: Option<PathBuf>,
    #[arg(long)]
    acceptance: Option<String>,
    #[arg(long, conflicts_with = "acceptance")]
    acceptance_file: Option<PathBuf>,
    #[arg(long)]
    evidence: Option<String>,
    #[arg(long, conflicts_with = "evidence")]
    evidence_file: Option<PathBuf>,
    #[arg(long)]
    decision: Option<String>,
    #[arg(long, conflicts_with = "decision")]
    decision_file: Option<PathBuf>,
    #[arg(long)]
    reason: Option<String>,
}
#[derive(Subcommand, Debug)]
enum DepCommand {
    Add {
        task: String,
        prerequisite: String,
        #[arg(long)]
        reason: String,
    },
    Remove {
        task: String,
        prerequisite: String,
        #[arg(long)]
        reason: String,
    },
}
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Task {
    id: String,
    title: String,
    description: String,
    acceptance: String,
    execution: String,
    state: String,
    worker: Option<String>,
    external_party: Option<String>,
    sources: Vec<String>,
    after: BTreeSet<String>,
    hold: Option<Value>,
    observation: Option<Value>,
    evidence: Option<String>,
    updated_at: u64,
}
type Tasks = BTreeMap<String, Task>;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}
fn nonempty(s: String, field: &str) -> Result<String> {
    if s.trim().is_empty() {
        Err(format!("invalid_input: {field} must not be empty"))
    } else {
        Ok(s)
    }
}
fn markdown(inline: &Option<String>, file: &Option<PathBuf>) -> Result<Option<String>> {
    let value = match (inline, file) {
        (Some(s), None) => Some(s.clone()),
        (None, Some(p)) if p.to_str() == Some("-") => {
            let mut s = String::new();
            std::io::stdin()
                .take(1_048_577)
                .read_to_string(&mut s)
                .map_err(|e| e.to_string())?;
            Some(s)
        }
        (None, Some(p)) => Some(std::fs::read_to_string(p).map_err(|e| e.to_string())?),
        (None, None) => None,
        _ => return Err("invalid_input: choose inline text OR file OR stdin".into()),
    };
    value
        .map(|s| {
            if s.len() > 1_048_576 {
                return Err("invalid_input: Markdown exceeds 1 MiB".into());
            }
            nonempty(s, "Markdown")
        })
        .transpose()
}
fn prepare(c: &mut Command, stdin_used: &mut bool) -> Result<()> {
    if let Command::Task { action } = c {
        let allowed = match action {
            TaskCommand::Add(_) => {
                "title description acceptance execution external-party after source"
            }
            TaskCommand::Update(_) => {
                "title description acceptance execution external-party source"
            }
            TaskCommand::Start(_) => "worker",
            TaskCommand::Done(_) => "evidence",
            TaskCommand::Block(_) => "description",
            TaskCommand::Unblock(_) => "decision source",
            TaskCommand::Observe(_) => "description source",
            TaskCommand::Remove(_) | TaskCommand::Reopen(_) => "reason",
            TaskCommand::Show { .. } => return Ok(()),
        };
        let a = match action {
            TaskCommand::Show { .. } => return Ok(()),
            TaskCommand::Add(a)
            | TaskCommand::Update(a)
            | TaskCommand::Start(a)
            | TaskCommand::Done(a)
            | TaskCommand::Block(a)
            | TaskCommand::Unblock(a)
            | TaskCommand::Observe(a)
            | TaskCommand::Remove(a)
            | TaskCommand::Reopen(a) => a,
        };
        for (name, present) in [
            ("title", a.title.is_some()),
            (
                "description",
                a.description.is_some() || a.description_file.is_some(),
            ),
            (
                "acceptance",
                a.acceptance.is_some() || a.acceptance_file.is_some(),
            ),
            (
                "evidence",
                a.evidence.is_some() || a.evidence_file.is_some(),
            ),
            (
                "decision",
                a.decision.is_some() || a.decision_file.is_some(),
            ),
            ("execution", a.execution.is_some()),
            ("worker", a.worker.is_some()),
            ("external-party", a.external_party.is_some()),
            ("after", !a.after.is_empty()),
            ("source", !a.source.is_empty()),
            ("reason", a.reason.is_some()),
        ] {
            if present && !allowed.split_whitespace().any(|x| x == name) {
                return Err(format!(
                    "invalid_input: --{name} is not supported for this task operation"
                ));
            }
        }
        for source in &a.source {
            nonempty(source.clone(), "source")?;
        }
        let stdin_fields = [
            &a.description_file,
            &a.acceptance_file,
            &a.evidence_file,
            &a.decision_file,
        ]
        .iter()
        .filter(|p| p.as_ref().and_then(|p| p.to_str()) == Some("-"))
        .count();
        if stdin_fields > 1 || (stdin_fields > 0 && *stdin_used) {
            return Err("invalid_input: only one field may consume stdin".into());
        }
        for (text, file) in [
            (&mut a.description, &mut a.description_file),
            (&mut a.acceptance, &mut a.acceptance_file),
            (&mut a.evidence, &mut a.evidence_file),
            (&mut a.decision, &mut a.decision_file),
        ] {
            if file.as_ref().and_then(|p| p.to_str()) == Some("-") {
                if *stdin_used {
                    return Err("invalid_input: only one field may consume stdin".into());
                }
                *stdin_used = true;
            }
            *text = markdown(text, file)?;
            *file = None;
        }
    }
    Ok(())
}
fn get<'a>(tasks: &'a mut Tasks, id: &str) -> Result<&'a mut Task> {
    let t = tasks
        .get_mut(id)
        .ok_or_else(|| format!("not_found: {id}"))?;
    if t.state == "removed" {
        return Err(format!("removed_task: {id}"));
    }
    Ok(t)
}
fn ready(t: &Task, ts: &Tasks) -> bool {
    t.state == "pending"
        && t.execution == "conductor"
        && t.hold.is_none()
        && t.after.iter().all(|id| ts[id].state == "done")
}
fn ready_ids(ts: &Tasks) -> BTreeSet<String> {
    ts.values()
        .filter(|t| ready(t, ts))
        .map(|t| t.id.clone())
        .collect()
}
fn validate(ts: &Tasks) -> Result<()> {
    fn visit(
        id: &str,
        ts: &Tasks,
        path: &mut Vec<String>,
        seen: &mut BTreeSet<String>,
    ) -> Result<()> {
        if path.iter().any(|x| x == id) {
            path.push(id.into());
            return Err(format!("cycle: {}", path.join(" -> ")));
        }
        if seen.contains(id) {
            return Ok(());
        }
        path.push(id.into());
        for dep in &ts[id].after {
            let p = ts
                .get(dep)
                .ok_or_else(|| format!("missing_prerequisite: {id} needs {dep}"))?;
            if p.state == "removed" {
                return Err(format!("removed_prerequisite: {id} needs {dep}"));
            }
            visit(dep, ts, path, seen)?;
        }
        path.pop();
        seen.insert(id.into());
        Ok(())
    }
    let mut seen = BTreeSet::new();
    for t in ts.values().filter(|t| t.state != "removed") {
        visit(&t.id, ts, &mut Vec::new(), &mut seen)?;
    }
    Ok(())
}
fn apply(c: &Command, ts: &mut Tasks) -> Result<()> {
    match c {
        Command::Dep { action } => {
            let (id, dep, reason, add) = match action {
                DepCommand::Add {
                    task,
                    prerequisite,
                    reason,
                } => (task, prerequisite, reason, true),
                DepCommand::Remove {
                    task,
                    prerequisite,
                    reason,
                } => (task, prerequisite, reason, false),
            };
            nonempty(reason.clone(), "reason")?;
            let satisfied = get(ts, dep)?.state == "done";
            let t = get(ts, id)?;
            if add && !satisfied && (t.state == "running" || t.state == "done") {
                return Err(
                    "unsafe_edit: cannot add unfinished prerequisite to running/done work".into(),
                );
            }
            if add {
                t.after.insert(dep.clone());
            } else if !t.after.remove(dep) {
                return Err("not_found: dependency".into());
            }
            t.updated_at = now();
        }
        Command::Task { action } => {
            let a = match action {
                TaskCommand::Show { .. } => return Err("invalid_batch: read command".into()),
                TaskCommand::Add(a)
                | TaskCommand::Update(a)
                | TaskCommand::Start(a)
                | TaskCommand::Done(a)
                | TaskCommand::Block(a)
                | TaskCommand::Unblock(a)
                | TaskCommand::Observe(a)
                | TaskCommand::Remove(a)
                | TaskCommand::Reopen(a) => a,
            };
            if matches!(action, TaskCommand::Add(_)) {
                if ts.contains_key(&a.id) {
                    return Err("already_exists: task ID is never reused".into());
                }
                if a.id.is_empty()
                    || !a
                        .id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
                {
                    return Err("invalid_input: ID must use ASCII letters, digits, - or _".into());
                }
                let execution = a.execution.clone().unwrap_or("conductor".into());
                if execution == "external" && a.source.is_empty() {
                    return Err("invalid_input: external task requires --source (use user-only:<context> if needed)".into());
                }
                ts.insert(
                    a.id.clone(),
                    Task {
                        id: a.id.clone(),
                        title: nonempty(
                            a.title.clone().ok_or("invalid_input: --title required")?,
                            "title",
                        )?,
                        description: a
                            .description
                            .clone()
                            .ok_or("invalid_input: --description[-file] required")?,
                        acceptance: a
                            .acceptance
                            .clone()
                            .ok_or("invalid_input: --acceptance[-file] required")?,
                        execution,
                        state: "pending".into(),
                        worker: None,
                        external_party: a.external_party.clone(),
                        sources: a.source.clone(),
                        after: a.after.iter().cloned().collect(),
                        hold: None,
                        observation: None,
                        evidence: None,
                        updated_at: now(),
                    },
                );
            } else {
                let before = ts.get(&a.id).cloned().ok_or("not_found: task")?;
                if matches!(action, TaskCommand::Start(_)) && !ready(&before, ts) {
                    return Err(
                        "not_ready: run `dagnabit explain <id>`; external tasks cannot start"
                            .into(),
                    );
                }
                if matches!(action, TaskCommand::Reopen(_)) {
                    fn depends(ts: &Tasks, id: &str, target: &str) -> bool {
                        ts[id]
                            .after
                            .iter()
                            .any(|p| p == target || depends(ts, p, target))
                    }
                    if ts.values().any(|t| {
                        (t.state == "running" || t.state == "done") && depends(ts, &t.id, &a.id)
                    }) {
                        return Err(
                            "unsafe_reopen: running/done descendant; add corrective work instead"
                                .into(),
                        );
                    }
                }
                let t = get(ts, &a.id)?;
                match action {
                    TaskCommand::Update(_) => {
                        if let Some(s) = &a.title {
                            t.title = nonempty(s.clone(), "title")?;
                        }
                        if let Some(s) = &a.description {
                            t.description = s.clone();
                        }
                        if let Some(s) = &a.acceptance {
                            t.acceptance = s.clone();
                        }
                        if let Some(e) = &a.execution {
                            if t.state != "pending" {
                                return Err(
                                    "unsafe_edit: execution changes require pending work".into()
                                );
                            }
                            t.execution = e.clone();
                        }
                        if !a.after.is_empty() {
                            return Err(
                                "invalid_input: use dep add/remove to edit prerequisites".into()
                            );
                        }
                        if !a.source.is_empty() {
                            t.sources = a.source.clone();
                        }
                        if t.execution == "external" && (t.sources.is_empty() || t.worker.is_some())
                        {
                            return Err(
                                "invalid_input: external task needs sources and no worker".into()
                            );
                        }
                        if let Some(s) = &a.external_party {
                            t.external_party = Some(s.clone());
                        }
                    }
                    TaskCommand::Start(_) => {
                        t.state = "running".into();
                        t.worker = a.worker.clone();
                    }
                    TaskCommand::Done(_) => {
                        if !["pending", "running"].contains(&t.state.as_str()) || t.hold.is_some() {
                            return Err("invalid_transition: done requires pending/running work without a human hold".into());
                        }
                        t.evidence = Some(
                            a.evidence
                                .clone()
                                .ok_or("invalid_input: --evidence[-file] required")?,
                        );
                        t.state = "done".into();
                    }
                    TaskCommand::Block(_) => {
                        if !["pending", "running"].contains(&t.state.as_str()) || t.hold.is_some() {
                            return Err(
                                "invalid_transition: block requires unblocked pending/running work"
                                    .into(),
                            );
                        }
                        t.hold = Some(
                            json!({"description":a.description.as_ref().ok_or("invalid_input: --description[-file] required")?,"at":now()}),
                        );
                    }
                    TaskCommand::Unblock(_) => {
                        if t.hold.is_none() {
                            return Err("invalid_transition: no human hold".into());
                        }
                        if a.source.is_empty() {
                            return Err(
                                "invalid_input: --source required for human decision provenance"
                                    .into(),
                            );
                        }
                        a.decision
                            .as_ref()
                            .ok_or("invalid_input: --decision[-file] required")?;
                        t.hold = None;
                    }
                    TaskCommand::Observe(_) => {
                        if t.execution != "external" {
                            return Err("invalid_transition: observe is for external tasks".into());
                        }
                        t.observation = Some(
                            json!({"at":now(),"description":a.description.as_ref().ok_or("invalid_input: --description[-file] required")?,"sources":a.source}),
                        );
                    }
                    TaskCommand::Remove(_) => {
                        nonempty(
                            a.reason.clone().ok_or("invalid_input: --reason required")?,
                            "reason",
                        )?;
                        if t.state == "running" {
                            return Err("unsafe_remove: checkpoint running work first".into());
                        }
                        t.state = "removed".into();
                    }
                    TaskCommand::Reopen(_) => {
                        if t.state != "done" {
                            return Err("invalid_transition: reopen requires done".into());
                        }
                        nonempty(
                            a.reason.clone().ok_or("invalid_input: --reason required")?,
                            "reason",
                        )?;
                        t.state = "pending".into();
                        t.evidence = None;
                    }
                    _ => unreachable!(),
                }
                t.updated_at = now();
            }
        }
        _ => return Err("invalid_batch: only task mutations and dep commands allowed".into()),
    }
    Ok(())
}
fn mermaid(
    ts: &Tasks,
    include_removed: bool,
    outstanding_only: bool,
    exclude: &[String],
) -> Result<String> {
    for id in exclude {
        if !ts.contains_key(id) {
            return Err(format!("not_found: excluded task {id}"));
        }
    }
    fn label(s: &str) -> String {
        s.chars()
            .map(|c| {
                if c.is_whitespace() || c.is_control() {
                    " ".into()
                } else if c.is_alphanumeric() || " -_.".contains(c) {
                    c.to_string()
                } else {
                    format!("#{};", c as u32)
                }
            })
            .collect()
    }
    fn wrapped(s: &str) -> String {
        let normalized: String = s
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let mut lines = Vec::new();
        let mut line = String::new();
        let mut width = 0;
        for word in normalized.split_whitespace() {
            if width > 0 && width + 1 + word.chars().count() > 36 {
                lines.push(label(&line));
                line.clear();
                width = 0;
            }
            if width > 0 {
                line.push(' ');
                width += 1;
            }
            for c in word.chars() {
                if width == 36 {
                    lines.push(label(&line));
                    line.clear();
                    width = 0;
                }
                line.push(c);
                width += 1;
            }
        }
        if !line.is_empty() {
            lines.push(label(&line));
        }
        lines.join("<br/>")
    }
    let mut out = String::from("flowchart TD\n");
    let outstanding: BTreeSet<&str> = ts
        .values()
        .filter(|t| matches!(t.state.as_str(), "pending" | "running"))
        .flat_map(|t| std::iter::once(t.id.as_str()).chain(t.after.iter().map(String::as_str)))
        .collect();
    let mut visible: Vec<&Task> = ts
        .values()
        .filter(|t| {
            (include_removed || t.state != "removed")
                && (!outstanding_only || outstanding.contains(t.id.as_str()))
        })
        .collect();
    if !exclude.is_empty() {
        let candidates: BTreeSet<&str> = visible.iter().map(|t| t.id.as_str()).collect();
        let prerequisites: BTreeSet<&str> = visible
            .iter()
            .flat_map(|t| t.after.iter().map(String::as_str))
            .collect();
        // Preserve original endpoints, not newly exposed orphan prerequisites.
        let mut pending: Vec<&str> = candidates.difference(&prerequisites).copied().collect();
        let excluded: BTreeSet<&str> = exclude.iter().map(String::as_str).collect();
        let mut retained = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !candidates.contains(id) || excluded.contains(id) || !retained.insert(id) {
                continue;
            }
            pending.extend(ts[id].after.iter().map(String::as_str));
        }
        visible.retain(|t| retained.contains(t.id.as_str()));
        out.push_str("  %% Display-only exclusions; readiness still uses the full task graph.\n");
    }
    if visible.is_empty() {
        out.push_str(if !exclude.is_empty() {
            "  empty[\"No tasks in this view\"]\n"
        } else if outstanding_only {
            "  empty[\"No outstanding tasks\"]\n"
        } else {
            "  empty[\"No tasks\"]\n"
        });
        return Ok(out);
    }
    // Internal IDs keep task IDs and titles out of Mermaid syntax.
    let ids: BTreeMap<&str, usize> = visible
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id.as_str(), i))
        .collect();
    out.push_str("  classDef done fill:#dcfce7,color:#111827,stroke:#475569\n");
    out.push_str("  classDef running fill:#fef9c3,color:#111827,stroke:#475569\n");
    out.push_str("  classDef conductor fill:#ffffff,color:#111827,stroke:#475569\n");
    out.push_str("  classDef external fill:#dbeafe,color:#111827,stroke:#475569\n");
    out.push_str(
        "  classDef removed fill:#f3f4f6,color:#111827,stroke:#6b7280,stroke-dasharray:5 5\n",
    );
    for t in &visible {
        let state = match t.state.as_str() {
            "removed" => "Removed",
            "done" => "Done",
            "running" => "Running",
            _ if ready(t, ts) => "Ready",
            _ if t.execution == "conductor" && t.hold.is_none() => "Waiting",
            _ => "Pending",
        };
        let external = if t.execution == "external" {
            " / External"
        } else {
            ""
        };
        let held = t.hold.is_some() && t.state != "removed" && t.state != "done";
        let hold = if held {
            "<br/>Awaiting human decision"
        } else {
            ""
        };
        let class = match t.state.as_str() {
            "done" => "done",
            "removed" => "removed",
            _ if t.execution == "external" => "external",
            "running" => "running",
            _ => "conductor",
        };
        let id = ids[t.id.as_str()];
        out.push_str(&format!(
            "  n{id}[\"{}<br/>{}<br/>{state}{external}{hold}\"]\n  class n{id} {class}\n",
            wrapped(&t.id),
            wrapped(&t.title)
        ));
        if held {
            out.push_str(&format!("  style n{id} stroke:#b91c1c,stroke-width:3px\n"));
        }
    }
    for t in visible {
        for p in &t.after {
            if let Some(parent) = ids.get(p.as_str()) {
                out.push_str(&format!("  n{parent} --> n{}\n", ids[t.id.as_str()]));
            }
        }
    }
    Ok(out)
}

fn summary(ts: &Tasks) -> Value {
    let external: Vec<Value> = ts.values().filter_map(|t| {
        let waiting: Vec<&Task> = t.after.iter().map(|id| &ts[id]).filter(|p| p.state != "done").collect();
        if t.execution != "conductor" || t.state != "pending" || t.hold.is_some() || waiting.is_empty() || waiting.iter().any(|p| p.execution != "external") { return None; }
        Some(json!({"task":t.id,"prerequisites":waiting.iter().map(|p| &p.id).collect::<Vec<_>>()}))
    }).collect();
    let ids: BTreeSet<String> = external
        .iter()
        .flat_map(|r| {
            r["prerequisites"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
        })
        .collect();
    json!({"ready":ready_ids(ts),"running":ts.values().filter(|t| t.state=="running").map(|t| &t.id).collect::<Vec<_>>(),"human_decisions":ts.values().filter(|t| t.hold.is_some() && t.state!="removed").collect::<Vec<_>>(),"external_waiting":external,"external_prerequisites":ids.iter().map(|id| &ts[id]).collect::<Vec<_>>(),"external_guidance":"Refresh linked GitHub/ticket sources. If status remains unclear, ask the user for an update. Record an observation; complete only against acceptance evidence. Reuse applicable recent observations; do not repeatedly ask the same question.","next_commands":["dagnabit ready","dagnabit explain <id>","dagnabit guide conductor"]})
}
fn load(db: &Connection) -> Result<(u64, Tasks)> {
    let (rev, raw): (u64, String) = db
        .query_row("SELECT revision, tasks FROM project WHERE id=1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|e| e.to_string())?;
    Ok((rev, serde_json::from_str(&raw).map_err(|e| e.to_string())?))
}
fn run(mut cli: Cli) -> Result<Value> {
    if let Some(Command::Guide { topic }) = &cli.command {
        return Ok(json!({"topic":topic,"guide":include_str!("../GUIDE.md")}));
    }
    let path = cli
        .db
        .as_ref()
        .ok_or("database_required: pass --db PATH or DAGNABIT_DB; run guide conductor for setup")?;
    let init = matches!(cli.command, Some(Command::Init { .. }));
    if let Some(Command::Init { project, repo }) = &cli.command {
        nonempty(project.clone(), "project")?;
        if !std::fs::canonicalize(repo)
            .map_err(|e| format!("invalid_repo: {e}"))?
            .is_dir()
        {
            return Err("invalid_repo: expected a directory".into());
        }
    }
    if init {
        if path.exists() {
            return Err("already_exists: database; inspect it rather than reinitialize".into());
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        let _f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
        }
    }
    let mut commands = if let Some(Command::Batch { file }) = &cli.command {
        let rows: Vec<Vec<String>> =
            serde_json::from_str(&std::fs::read_to_string(file).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if rows.is_empty() {
            return Err("invalid_batch: empty batch".into());
        }
        rows.into_iter()
            .map(|row| {
                Cli::try_parse_from(std::iter::once("dagnabit".to_string()).chain(row))
                    .map_err(|e| e.to_string())
                    .and_then(|c| c.command.ok_or("invalid_batch: missing command".into()))
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        cli.command.take().into_iter().collect()
    };
    let mut stdin_used = false;
    for c in &mut commands {
        prepare(c, &mut stdin_used)?;
    }
    let write = init
        || commands.iter().any(|c| {
            matches!(
                c,
                Command::Dep { .. }
                    | Command::Task {
                        action: TaskCommand::Add(_)
                            | TaskCommand::Update(_)
                            | TaskCommand::Start(_)
                            | TaskCommand::Done(_)
                            | TaskCommand::Block(_)
                            | TaskCommand::Unblock(_)
                            | TaskCommand::Observe(_)
                            | TaskCommand::Remove(_)
                            | TaskCommand::Reopen(_)
                    }
            )
        });
    let flags = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let mut db =
        Connection::open_with_flags(path, flags).map_err(|e| format!("database_open: {e}"))?;
    db.busy_timeout(std::time::Duration::from_millis(cli.busy_timeout_ms))
        .map_err(|e| e.to_string())?;
    if init {
        let Command::Init { project, repo } = &commands[0] else {
            unreachable!()
        };
        let repo = std::fs::canonicalize(repo).map_err(|e| format!("invalid_repo: {e}"))?;
        nonempty(project.clone(), "project")?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; BEGIN IMMEDIATE; CREATE TABLE project(id INTEGER PRIMARY KEY CHECK(id=1), name TEXT NOT NULL, repo TEXT NOT NULL, revision INTEGER NOT NULL, tasks TEXT NOT NULL); CREATE TABLE events(revision INTEGER PRIMARY KEY, at INTEGER NOT NULL, request TEXT NOT NULL, receipt TEXT NOT NULL, request_id TEXT UNIQUE); PRAGMA user_version=1;").map_err(|e| e.to_string())?;
        db.execute(
            "INSERT INTO project VALUES(1,?1,?2,0,'{}')",
            params![project, repo.to_string_lossy()],
        )
        .map_err(|e| e.to_string())?;
        db.execute_batch("COMMIT").map_err(|e| e.to_string())?;
        return Ok(
            json!({"schema_version":1,"database":path,"project":project,"revision":0,"next_commands":["dagnabit guide conductor","dagnabit task add --help"]}),
        );
    }
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if version != 1 {
        return Err(
            "schema_mismatch: unsupported database version; do not migrate automatically".into(),
        );
    }
    if write {
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")
            .map_err(|e| e.to_string())?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| format!("write_busy_or_failed: {e}; retry with the same --request-id"))?;
        let request = format!("{commands:?}");
        if let Some(key) = &cli.request_id {
            let mut stmt = tx
                .prepare("SELECT request,receipt FROM events WHERE request_id=?1")
                .map_err(|e| e.to_string())?;
            let mut rows = stmt.query([key]).map_err(|e| e.to_string())?;
            if let Some(row) = rows.next().map_err(|e| e.to_string())? {
                let prior: String = row.get(0).map_err(|e| e.to_string())?;
                if prior != request {
                    return Err("idempotency_conflict: key used for a different request".into());
                }
                let s: String = row.get(1).map_err(|e| e.to_string())?;
                return serde_json::from_str(&s).map_err(|e| e.to_string());
            }
        }
        let (rev, mut tasks) = load(&tx)?;
        if cli.expect_revision.is_some_and(|r| r != rev) {
            return Err(format!(
                "stale_revision: current revision is {rev}; reread graph"
            ));
        }
        let before = tasks.clone();
        let old = ready_ids(&tasks);
        for c in &commands {
            apply(c, &mut tasks)?;
        }
        validate(&tasks)?;
        for t in tasks
            .values()
            .filter(|t| t.state == "done" || t.state == "running")
        {
            if t.after.iter().any(|p| tasks[p].state != "done") {
                return Err(format!(
                    "unsafe_transition: {} has unfinished prerequisites",
                    t.id
                ));
            }
        }
        let ready = ready_ids(&tasks);
        let changed: Vec<&Task> = tasks
            .values()
            .filter(|t| {
                serde_json::to_value(t).unwrap() != serde_json::to_value(before.get(&t.id)).unwrap()
            })
            .collect();
        let cleanup_guidance: Vec<Value> = changed.iter()
            .filter(|t| t.execution == "conductor" && matches!(t.state.as_str(), "done" | "removed")
                && before.get(&t.id).is_none_or(|previous| previous.state != t.state))
            .map(|t| json!({
                "task": t.id,
                "worker": t.worker,
                "next_command": "dagnabit guide conductor",
                "instruction": "Reconcile associated workers and worktrees using the task brief and live runtime/Git evidence. Verify ownership and whether other tasks, PRs, reviews or rollout work still need them. Checkpoint and obtain acknowledgment before stopping an owned worker through the authorized runtime. Preserve dirty, untracked, ignored and unmerged work; use the repository's confirmed worktree-close procedure only when authorized and no longer needed. Record resources released or retained, why and the next owner/action in conductor state. Completion/removal grants no cleanup authority; dagnabit stops or deletes nothing."
            }))
            .collect();
        let receipt = json!({"schema_version":1,"database":path,"revision":rev+1,"result":changed,"newly_ready":ready.difference(&old).collect::<Vec<_>>(),"no_longer_ready":old.difference(&ready).collect::<Vec<_>>(),"status":summary(&tasks),"cleanup_guidance":cleanup_guidance});
        tx.execute(
            "UPDATE project SET revision=?1,tasks=?2 WHERE id=1",
            params![rev + 1, serde_json::to_string(&tasks).unwrap()],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO events VALUES(?1,?2,?3,?4,?5)",
            params![rev + 1, now(), request, receipt.to_string(), cli.request_id],
        )
        .map_err(|e| e.to_string())?;
        tx.commit()
            .map_err(|e| format!("commit_failed: {e}; reconcile using --request-id"))?;
        return Ok(receipt);
    }
    if let Some(Command::Backup { destination }) = commands.first() {
        if destination.exists() {
            return Err("already_exists: backup destination".into());
        }
        db.execute(
            "VACUUM INTO ?1",
            [destination.to_string_lossy().to_string()],
        )
        .map_err(|e| e.to_string())?;
        return Ok(json!({"backup":destination}));
    }
    let tx = db.transaction().map_err(|e| e.to_string())?;
    let (rev, tasks) = load(&tx)?;
    let result = match commands.first() {
        Some(Command::Graph {
            format: GraphFormat::Json,
            include_removed,
            outstanding_only,
            exclude,
        }) if !include_removed && !outstanding_only && exclude.is_empty() => json!(tasks),
        Some(Command::Graph {
            format: GraphFormat::Mermaid,
            include_removed,
            outstanding_only,
            exclude,
        }) => json!(mermaid(&tasks, *include_removed, *outstanding_only, exclude)?),
        Some(Command::Graph { .. }) => return Err("invalid_input: --include-removed, --outstanding-only and --exclude apply only to --format mermaid; JSON snapshots include all tasks".into()),
        Some(Command::Task {
            action: TaskCommand::Show { id },
        }) => json!(tasks.get(id).ok_or("not_found: task")?),
        Some(Command::Explain { id }) => {
            fn chain(id: &str, ts: &Tasks, out: &mut BTreeSet<String>) {
                for p in &ts[id].after {
                    if ts[p].state != "done" && out.insert(p.clone()) {
                        chain(p, ts, out);
                    }
                }
            }
            let t = tasks.get(id).ok_or("not_found: task")?;
            let mut ids = BTreeSet::new();
            chain(id, &tasks, &mut ids);
            json!({"task":t,"ready":ready(t,&tasks),"unfinished_prerequisites":ids.iter().map(|p|&tasks[p]).collect::<Vec<_>>(),"guidance":"Inspect every intermediate action. External completion does not complete intermediate conductor work; readiness grants no authority."})
        }
        Some(Command::History) => {
            let mut stmt = tx
                .prepare("SELECT revision,at,request FROM events ORDER BY revision DESC LIMIT 100")
                .map_err(|e| e.to_string())?;
            let rows=stmt.query_map([],|r|Ok(json!({"revision":r.get::<_,u64>(0)?,"at":r.get::<_,u64>(1)?,"request":r.get::<_,String>(2)?}))).map_err(|e|e.to_string())?;
            json!(rows
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?)
        }
        _ => summary(&tasks),
    };
    let (project, repo): (String, String) = tx
        .query_row("SELECT name,repo FROM project WHERE id=1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|e| e.to_string())?;
    Ok(
        json!({"schema_version":1,"database":path,"project":project,"repo":repo,"revision":rev,"result":result}),
    )
}
fn main() {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e)
            if matches!(
                e.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) =>
        {
            e.exit()
        }
        Err(e) => {
            eprintln!(
                "{}",
                json!({"error":format!("invalid_input: {e}"),"next_commands":["dagnabit --help"]})
            );
            std::process::exit(2);
        }
    };
    let raw_mermaid = !cli.json
        && matches!(
            &cli.command,
            Some(Command::Graph {
                format: GraphFormat::Mermaid,
                ..
            })
        );
    match run(cli) {
        Ok(v) if raw_mermaid => print!("{}", v["result"].as_str().expect("Mermaid graph result")),
        Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
        Err(e) => {
            eprintln!(
                "{}",
                json!({"error":e,"next_commands":["dagnabit --help","dagnabit guide conductor"]})
            );
            std::process::exit(1);
        }
    }
}
