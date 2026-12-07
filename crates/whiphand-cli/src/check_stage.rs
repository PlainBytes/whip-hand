//! `whiphand check-stage`: the deterministic checks a staged workflow runs
//! as a `command` step before any AI reviewer starts, and `--collect`, which
//! gathers every stage's Verify commands at the end of planning for a human
//! to approve and freezes them in `verify.lock`. No model, no tokens: the
//! parsing and comparing is `whiphand_core::stage_check`, this is the I/O.
//!
//! Output is plain lines a human and an agent both read (`[ok]`, `[FAIL]`,
//! `[explained]`, `[skipped]`), every failure reported rather than the
//! first, and ends with a `VERDICT: PASS|FAIL` line, the failures repeated
//! above it so a log's tail holds them. Exit 0 on pass, 1 on any failure,
//! 2 on a usage error or a miswired step (a missing run folder, lock, run.json
//! or required stage file), which checks nothing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use whiphand_core::engine::command::path_with_shell_dir;
use whiphand_core::engine::diff::working_diff_files;
use whiphand_core::engine::stages::{discover_stages, stage_id_of, stage_title_of};
use whiphand_core::node_path;
use whiphand_core::path_form::same_path;
use whiphand_core::process::git::{GitResult, show_toplevel};
use whiphand_core::process::shell::{ShellResult, resolve_shell, shell_refusal};
use whiphand_core::stage_check::{
    CHANGED, DEVIATIONS, FILES, LockedStage, VERIFY_LOCK, VERIFY_MD, VerifyLock, classify_scope,
    compare_changed, deviations_text, parse_changed, parse_files, parse_verify, render_verify_md,
    sha256_hex,
};

use crate::commands::{CmdResult, USAGE_ERROR};
use crate::io::{err_line, out_line};

pub struct CheckStageArgs {
    pub collect: bool,
    /// The stage file; `$WHIPHAND_STAGE_PATH` when omitted.
    pub stage: Option<String>,
    /// The execute report; `$WHIPHAND_ARTIFACT_EXECUTE` when omitted.
    pub report: Option<String>,
    /// The run folder; `$WHIPHAND_RUN_DIR` when omitted.
    pub run_dir: Option<String>,
    /// The work tree (`-C`).
    pub dir: String,
    /// `--require-stage`: no stage file is a wiring error, not a skip.
    pub require_stage: bool,
    /// `--approved-by <step>`: the gate whose attestation `verify.lock` must match.
    pub approved_by: Option<String>,
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

pub async fn check_stage(a: CheckStageArgs) -> CmdResult {
    let run_dir = a.run_dir.or_else(|| env_nonempty("WHIPHAND_RUN_DIR"));
    if a.collect {
        let Some(run_dir) = run_dir else {
            err_line(
                "✘ check-stage --collect needs the run folder: pass --run-dir, or run it from a workflow step, \
                 which sets WHIPHAND_RUN_DIR",
            );
            return Ok(USAGE_ERROR);
        };
        return Ok(collect(Path::new(&node_path::resolve(&run_dir))));
    }
    let stage = a.stage.or_else(|| env_nonempty("WHIPHAND_STAGE_PATH"));
    let report = a
        .report
        .or_else(|| env_nonempty("WHIPHAND_ARTIFACT_EXECUTE"));
    Ok(check(Check {
        stage: stage.map(|s| PathBuf::from(node_path::resolve(&s))),
        report: report.map(|r| PathBuf::from(node_path::resolve(&r))),
        run_dir: run_dir.map(|d| PathBuf::from(node_path::resolve(&d))),
        workdir: PathBuf::from(node_path::resolve(&a.dir)),
        require_stage: a.require_stage,
        approved_by: a.approved_by,
    })
    .await)
}

/// The closing lines: every failure again, then the verdict. The exit code.
fn finish(failures: &[String]) -> i32 {
    if failures.is_empty() {
        out_line("\nVERDICT: PASS");
        return 0;
    }
    let mut text = format!("\n{}:\n", plural(failures.len(), "failure"));
    for f in failures {
        text.push_str(&format!("- {f}\n"));
    }
    text.push_str("VERDICT: FAIL");
    out_line(&text);
    1
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

fn read_text(path: &Path) -> Result<(Vec<u8>, String), String> {
    std::fs::read(path)
        .map(|b| {
            let t = String::from_utf8_lossy(&b).into_owned();
            (b, t)
        })
        .map_err(|e| {
            whiphand_core::process::launch::node_error_message(&e, &path.to_string_lossy())
        })
}

// ---------------------------------------------------------------- --collect

/// Every stage file in `<run_dir>/plans/` read for its `## Files` and
/// `## Verify`; with none unreadable, `verify.md` and `verify.lock` written
/// to the run folder and `verify.md` printed. A failure leaves neither file
/// behind, so an earlier approval's lock cannot outlive a plan that changed.
fn collect(run_dir: &Path) -> i32 {
    let md_path = run_dir.join(VERIFY_MD);
    let lock_path = run_dir.join(VERIFY_LOCK);
    for stale in [&md_path, &lock_path] {
        if let Err(e) = std::fs::remove_file(stale)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            out_line(&format!(
                "[FAIL] cannot remove the old {}: {e}",
                stale.display()
            ));
            return finish(&[format!("cannot remove {}", stale.display())]);
        }
    }
    let plans = run_dir.join("plans");
    let plans_str = plans.to_string_lossy().replace('\\', "/");
    let stages = if plans.is_dir() {
        match discover_stages(&plans_str, "*.md") {
            Ok(s) => s,
            Err(e) => {
                out_line(&format!("[FAIL] {e}"));
                return finish(&[e]);
            }
        }
    } else {
        Vec::new()
    };
    if stages.is_empty() {
        let f = format!(
            "no stage files in {plans_str}/: the plan writes one NN-slug.md per stage there"
        );
        out_line(&format!("[FAIL] {f}"));
        return finish(&[f]);
    }
    let mut failures = Vec::new();
    let mut entries: Vec<(String, LockedStage)> = Vec::new();
    for stage in &stages {
        let file = format!("{}.md", stage.id);
        let file = Path::new(&stage.path)
            .file_name()
            .map_or(file, |f| f.to_string_lossy().into_owned());
        let (bytes, text) = match read_text(Path::new(&stage.path)) {
            Ok(r) => r,
            Err(e) => {
                failures.push(format!("{file}: {e}"));
                continue;
            }
        };
        let mut errors = Vec::new();
        if let Err(e) = parse_files(&text) {
            errors.extend(e);
        }
        let commands = match parse_verify(&text) {
            Ok(c) => c,
            Err(e) => {
                errors.extend(e);
                Vec::new()
            }
        };
        if !errors.is_empty() {
            failures.extend(errors.iter().map(|e| format!("{file}: {e}")));
            continue;
        }
        entries.push((
            stage_title_of(&text, &stage.id),
            LockedStage {
                id: stage.id.clone(),
                file,
                sha256: sha256_hex(&bytes),
                commands,
            },
        ));
    }
    if !failures.is_empty() {
        out_line(&format!(
            "[FAIL] {} of {} cannot be read; fix every section named below:",
            plural(
                failures
                    .iter()
                    .map(|f| f.split(':').next().unwrap_or_default())
                    .collect::<BTreeSet<_>>()
                    .len(),
                "stage file"
            ),
            stages.len()
        ));
        for f in &failures {
            out_line(&format!("  {f}"));
        }
        return finish(&failures);
    }
    let md = render_verify_md(&entries);
    let lock = VerifyLock::new(entries.into_iter().map(|(_, s)| s).collect());
    for (path, data) in [(&md_path, md.as_str()), (&lock_path, &lock.to_json())] {
        if let Err(e) = whiphand_core::durable_fs::write_file_atomic(path, data.as_bytes()) {
            let f = format!("cannot write {}: {e}", path.display());
            out_line(&format!("[FAIL] {f}"));
            return finish(&[f]);
        }
    }
    out_line(&md);
    out_line(&format!(
        "[ok] wrote {VERIFY_MD} and {VERIFY_LOCK} to {}",
        run_dir.to_string_lossy().replace('\\', "/")
    ));
    finish(&[])
}

// ---------------------------------------------------------------- the checks

struct Check {
    stage: Option<PathBuf>,
    report: Option<PathBuf>,
    run_dir: Option<PathBuf>,
    workdir: PathBuf,
    require_stage: bool,
    approved_by: Option<String>,
}

/// Prints and collects check lines as they happen, so a Verify command's own
/// output lands between them in order.
#[derive(Default)]
struct Log {
    failures: Vec<String>,
}

impl Log {
    fn ok(&self, check: &str, text: &str) {
        out_line(&format!("[ok] {check}: {text}"));
    }
    fn note(&self, tag: &str, check: &str, text: &str) {
        out_line(&format!("[{tag}] {check}: {text}"));
    }
    fn fail(&mut self, check: &str, text: impl Into<String>) {
        let line = format!("{check}: {}", text.into());
        out_line(&format!("[FAIL] {line}"));
        self.failures.push(line);
    }
}

/// The changed paths in the work tree's repository against HEAD, untracked
/// included, both sides of a rename, `.whiphand` paths left out.
async fn changed_paths(workdir: &Path) -> Result<Vec<String>, String> {
    let shown = fwd(workdir);
    let top = match show_toplevel(workdir).await {
        GitResult::Ok(t) => t,
        GitResult::NotARepo => return Err(format!("{shown} is not in a git repository")),
        GitResult::Unavailable(reason) => return Err(reason),
    };
    let diff = match working_diff_files(Path::new(&top), usize::MAX).await {
        Ok(Some(d)) => d,
        Ok(None) => return Err(format!("{shown} is not in a git repository")),
        Err(e) => return Err(e),
    };
    let mut paths = BTreeSet::new();
    for f in diff.files {
        paths.insert(f.path);
        if let Some(old) = f.old_path {
            paths.insert(old);
        }
    }
    Ok(paths
        .into_iter()
        .filter(|p| !p.split('/').any(|seg| same_path(seg, ".whiphand")))
        .collect())
}

fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// A stage file, read.
struct StageIn {
    path: PathBuf,
    id: String,
    file: String,
    bytes: Vec<u8>,
    text: String,
}

/// What the checks need from outside the work tree, read before any check
/// runs. A problem here is the step's wiring, not the executor's work: it
/// stops the command with exit 2 and checks nothing.
struct Wired {
    stage: Option<StageIn>,
    /// `verify.lock`'s path and bytes, when a stage or `--approved-by` needs it.
    lock: Option<(PathBuf, Vec<u8>)>,
    /// `run.json`, when `--approved-by` needs it.
    manifest: Option<serde_json::Value>,
}

fn wire(c: &Check) -> Result<Wired, Vec<String>> {
    let mut errors = Vec::new();
    let stage = match &c.stage {
        None => {
            if c.require_stage {
                errors.push(
                    "no stage file: --require-stage was given, but there is no stage argument and \
                     WHIPHAND_STAGE_PATH is not set (is this step inside a stages step?)"
                        .to_string(),
                );
            }
            None
        }
        Some(path) => match read_text(path) {
            Ok((bytes, text)) => {
                let file = path
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default();
                Some(StageIn {
                    path: path.clone(),
                    id: stage_id_of(&file),
                    file,
                    bytes,
                    text,
                })
            }
            Err(e) => {
                errors.push(format!("cannot read the stage file: {e}"));
                None
            }
        },
    };
    let needs_lock = c.stage.is_some() || c.approved_by.is_some();
    let mut lock = None;
    let mut manifest = None;
    match (&c.run_dir, needs_lock) {
        (_, false) => {}
        (None, true) => errors.push(format!(
            "no run folder to find {VERIFY_LOCK} in: pass --run-dir, or run it from a workflow step \
             (WHIPHAND_RUN_DIR)"
        )),
        (Some(run_dir), true) => {
            let path = run_dir.join(VERIFY_LOCK);
            match std::fs::read(&path) {
                Ok(bytes) => lock = Some((path, bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => errors.push(format!(
                    "no {VERIFY_LOCK} at {}: the Verify commands were never collected \
                     (whiphand check-stage --collect, at the end of planning)",
                    fwd(&path)
                )),
                Err(e) => errors.push(format!("cannot read {}: {e}", fwd(&path))),
            }
            if let Some(step) = &c.approved_by {
                let path = run_dir.join("run.json");
                let parsed = std::fs::read_to_string(&path)
                    .map_err(|e| format!("cannot read {}: {e}", fwd(&path)))
                    .and_then(|t| {
                        serde_json::from_str::<serde_json::Value>(&t)
                            .map_err(|e| format!("{} is not JSON: {e}", fwd(&path)))
                    });
                match parsed {
                    Ok(m) if rows_of(&m, step).next().is_none() => errors.push(format!(
                        "--approved-by {step}: {} records no step '{step}'",
                        fwd(&path)
                    )),
                    Ok(m) => manifest = Some(m),
                    Err(e) => errors.push(e),
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(Wired {
            stage,
            lock,
            manifest,
        })
    } else {
        Err(errors)
    }
}

/// `run.json`'s rows for `step`, in order.
fn rows_of<'a>(
    manifest: &'a serde_json::Value,
    step: &'a str,
) -> impl Iterator<Item = &'a serde_json::Value> + 'a {
    manifest["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(move |r| r["id"].as_str() == Some(step))
}

fn same_file(a: &str, b: &Path) -> bool {
    if same_path(a, &fwd(b)) {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// `verify.lock` against what the gate `step` attested when a human
/// answered it *continue*. Only the step's latest row counts: an earlier
/// approval does not outlive a later retry. An attested `verify.md` beside
/// the lock is held to its hash too, when it is still there to read.
fn check_approval(
    log: &mut Log,
    manifest: &serde_json::Value,
    step: &str,
    lock_path: &Path,
    lock_bytes: &[u8],
) {
    let latest = rows_of(manifest, step).last();
    let attested = latest
        .filter(|r| r["status"].as_str() == Some("done"))
        .and_then(|r| r["attested"].as_array());
    let Some(attested) = attested else {
        log.fail(
            "approval",
            format!(
                "the latest answer to '{step}' was not an approval: run.json records no attestation \
                 on it (it was not answered continue, it has not been answered yet, or it has no `attest:`)"
            ),
        );
        return;
    };
    let entry = attested
        .iter()
        .find(|a| a["path"].as_str().is_some_and(|p| same_file(p, lock_path)));
    let Some(entry) = entry else {
        let names: Vec<&str> = attested.iter().filter_map(|a| a["path"].as_str()).collect();
        log.fail(
            "approval",
            format!(
                "step '{step}' attested {}, not {}",
                if names.is_empty() {
                    "nothing".to_string()
                } else {
                    names.join(", ")
                },
                fwd(lock_path)
            ),
        );
        return;
    };
    let mut held = vec![(VERIFY_LOCK, entry, lock_bytes.to_vec())];
    let md_path = lock_path.with_file_name(VERIFY_MD);
    if let Some(md) = attested
        .iter()
        .find(|a| a["path"].as_str().is_some_and(|p| same_file(p, &md_path)))
    {
        match std::fs::read(&md_path) {
            Ok(bytes) => held.push((VERIFY_MD, md, bytes)),
            Err(e) => log.fail(
                "approval",
                format!("step '{step}' attested {VERIFY_MD}, which cannot be read now: {e}"),
            ),
        }
    }
    for (name, entry, bytes) in held {
        let approved = entry["sha256"].as_str().unwrap_or_default();
        let now = sha256_hex(&bytes);
        if approved == now {
            log.ok(
                "approval",
                &format!(
                    "{name} is what step '{step}' approved (sha256 {})",
                    short(&now)
                ),
            );
        } else {
            log.fail(
                "approval",
                format!(
                    "{name} changed after step '{step}' approved it (sha256 {} approved, {} now)",
                    short(approved),
                    short(&now)
                ),
            );
        }
    }
}

async fn check(c: Check) -> i32 {
    let wired = match wire(&c) {
        Ok(w) => w,
        Err(errors) => {
            for e in &errors {
                out_line(&format!("[ERROR] {e}"));
            }
            out_line(
                "\ncheck-stage cannot run: the step that calls it is miswired, so nothing was checked.\n\
                 VERDICT: FAIL",
            );
            return USAGE_ERROR;
        }
    };
    let mut log = Log::default();
    let stage = wired.stage.as_ref();
    match stage {
        Some(s) => out_line(&format!("check-stage: stage {} ({})", s.id, fwd(&s.path))),
        None => out_line(
            "check-stage: no stage file (not inside a stages step, and no stage argument); \
             the scope, stage-file and Verify checks are skipped",
        ),
    }

    // 1. A non-empty diff.
    let changed = match changed_paths(&c.workdir).await {
        Ok(paths) if paths.is_empty() => {
            log.fail(
                "diff",
                "the stage changed nothing: no tracked or untracked changes outside .whiphand",
            );
            Some(paths)
        }
        Ok(paths) => {
            log.ok(
                "diff",
                &format!("{} against HEAD", plural(paths.len(), "changed path")),
            );
            Some(paths)
        }
        Err(e) => {
            log.fail("diff", e);
            None
        }
    };

    let report_text = match &c.report {
        None => None,
        Some(path) => match read_text(path) {
            Ok((_, t)) => Some(t),
            Err(e) => {
                log.fail("report", format!("cannot read the execute report: {e}"));
                None
            }
        },
    };
    let deviations = report_text.as_deref().and_then(deviations_text);

    // 2. Scope.
    match (stage, &changed) {
        (None, _) => log.note("skipped", "scope", "no stage file"),
        (_, None) => log.note("skipped", "scope", "no diff to check"),
        (Some(s), Some(paths)) => match parse_files(&s.text) {
            Err(errors) => {
                for e in errors {
                    log.fail("scope", format!("stage file {e}"));
                }
            }
            Ok(files) => {
                let r = classify_scope(paths, &files, deviations.as_deref());
                if !r.in_scope.is_empty() {
                    log.ok(
                        "scope",
                        &format!("{} within ## {FILES}", plural(r.in_scope.len(), "path")),
                    );
                }
                for p in &r.explained {
                    log.note(
                        "explained",
                        "scope",
                        &format!(
                            "{p} is outside ## {FILES}; the report names it under ## {DEVIATIONS} \
                             (the reviewer judges the reason)"
                        ),
                    );
                }
                for p in &r.unexplained {
                    let why = if report_text.is_some() && deviations.is_none() {
                        format!("the report has no ## {DEVIATIONS} section to explain it")
                    } else {
                        format!("not named under the report's ## {DEVIATIONS}")
                    };
                    log.fail("scope", format!("{p} is outside ## {FILES}, and {why}"));
                }
            }
        },
    }

    // 3. The report's ## Changed against the diff.
    match (&report_text, &changed) {
        (None, _) if c.report.is_none() => log.fail(
            "changed",
            "no execute report: pass --report, or list the executor's step in this step's inputs \
             (as `execute`, it is exported as WHIPHAND_ARTIFACT_EXECUTE)",
        ),
        (None, _) => log.note("skipped", "changed", "the report could not be read"),
        (_, None) => log.note("skipped", "changed", "no diff to compare with"),
        (Some(text), Some(paths)) => match parse_changed(text) {
            Err(errors) => {
                for e in errors {
                    log.fail("changed", format!("report {e}"));
                }
            }
            Ok(claimed) => {
                let r = compare_changed(&claimed, paths);
                for p in &r.unlisted {
                    log.fail(
                        "changed",
                        format!("{p} changed but is not listed under ## {CHANGED}"),
                    );
                }
                for p in &r.not_changed {
                    log.fail(
                        "changed",
                        format!("{p} is listed under ## {CHANGED} but did not change"),
                    );
                }
                if r.unlisted.is_empty() && r.not_changed.is_empty() {
                    log.ok("changed", &format!("## {CHANGED} matches the diff"));
                }
            }
        },
    }

    // 4. verify.lock against what the gate approved.
    // Commands from a lock no human approved are never run.
    let approved = match (&c.approved_by, &wired.manifest, &wired.lock) {
        (Some(step), Some(manifest), Some((path, bytes))) => {
            let before = log.failures.len();
            check_approval(&mut log, manifest, step, path, bytes);
            log.failures.len() == before
        }
        _ => {
            log.note(
                "skipped",
                "approval",
                "no --approved-by: verify.lock is not checked against a human's approval",
            );
            true
        }
    };

    // 5. The stage file against verify.lock, then 6. its frozen Verify commands.
    match (stage, &wired.lock) {
        (Some(s), Some((path, bytes))) => {
            let lock = VerifyLock::parse(&String::from_utf8_lossy(bytes))
                .map_err(|e| format!("{}: {e}", fwd(path)))
                .and_then(|lock| {
                    lock.stage(&s.id).cloned().ok_or_else(|| {
                        format!(
                            "stage {} is not in {VERIFY_LOCK}: its Verify commands were never approved",
                            s.id
                        )
                    })
                });
            match lock {
                Ok(locked) => {
                    let now = sha256_hex(&s.bytes);
                    if now == locked.sha256 {
                        log.ok(
                            "stage file",
                            &format!("{} is as approved (sha256 {})", s.file, short(&now)),
                        );
                    } else {
                        log.fail(
                            "stage file",
                            format!(
                                "{} changed after its Verify commands were approved (sha256 {} in {VERIFY_LOCK}, {} now)",
                                s.file,
                                short(&locked.sha256),
                                short(&now)
                            ),
                        );
                    }
                    if approved {
                        run_verify(&mut log, &locked.commands, &c.workdir);
                    } else {
                        log.note("skipped", "verify", "the lock is not the approved one");
                    }
                }
                Err(e) => {
                    log.fail("stage file", e);
                    log.note(
                        "skipped",
                        "verify",
                        &format!("no approved commands in {VERIFY_LOCK}"),
                    );
                }
            }
        }
        _ => {
            log.note("skipped", "stage file", "no stage file");
            log.note("skipped", "verify", "no stage file");
        }
    }

    finish(&log.failures)
}

fn short(hash: &str) -> &str {
    hash.get(..12).unwrap_or(hash)
}

/// Each frozen command through the POSIX shell command steps use, in the
/// work tree, its output going straight to ours.
fn run_verify(log: &mut Log, commands: &[String], workdir: &Path) {
    if commands.is_empty() {
        log.ok("verify", "the stage has no Verify commands");
        return;
    }
    let shell = match resolve_shell() {
        ShellResult::Ok(s) => s,
        ShellResult::Missing {
            reason,
            remediation,
        } => {
            log.fail("verify", shell_refusal(&reason, &remediation));
            return;
        }
    };
    for (n, command) in commands.iter().enumerate() {
        let label = format!("verify {}/{}", n + 1, commands.len());
        out_line(&format!("\n$ {command}"));
        let mut cmd = std::process::Command::new(&shell);
        cmd.arg("-c")
            .arg(command)
            .current_dir(workdir)
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        if cfg!(windows) {
            cmd.env(
                "PATH",
                path_with_shell_dir(&shell, std::env::var("PATH").ok().as_deref()),
            );
        }
        match cmd.status() {
            Ok(status) => match status.code() {
                Some(0) => log.ok(&label, "exit 0"),
                Some(code) => log.fail(&label, format!("exit {code}: {command}")),
                None => log.fail(&label, format!("killed by a signal: {command}")),
            },
            Err(e) => log.fail(&label, format!("could not start {shell}: {e}")),
        }
    }
}
