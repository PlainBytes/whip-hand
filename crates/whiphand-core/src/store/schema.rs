//! `runManifestSchema.safeParse`, as far as the store depends on it: whether
//! a `run.json` parses at all (a run that does not is `status: 'unknown'`),
//! and the object zod hands back, which is not the input but a rebuild of it
//! in the schema's key order, unknown keys stripped and `kind` defaulted.
//! That order is what a resumed run's manifest starts from, so it is part of
//! the bytes a resume writes.
//!
//! [`reader_schema_fingerprint`] hashes that shape, the manifest versions a
//! `run.json` may record, the version a new run is written at, and the shape
//! [`read_fence`](crate::store::markers::read_fence) reads from a run's
//! `.fenced` marker. `tests/run_store_corpus.rs` fails the build when it
//! changes without a run in `tests/fixtures/run-store/` that the new reader was
//! checked against. The fingerprint covers declared shapes only; what the
//! store does with them (the `check` interpreter below, the post-processing in
//! `store::runs`, the `run.log` rows the TUI and the desktop parse, and the
//! `workflow.yaml` snapshot, as far as the corpus's small workflow exercises
//! it) is covered only by the corpus test reading, showing and resuming the
//! corpus runs. `events.ndjson` is written and never read back.

use std::fmt::Write as _;
use std::sync::LazyLock;

use sha2::{Digest, Sha256};

use crate::jsval::{JsObject, JsValue, ObjExt};
use crate::store::journal::MANIFEST_VERSION;
use crate::store::markers::{
    FENCE_LEASE_KEY, FENCE_MARKER_NAME, FENCE_REASON_DEFAULT, FENCE_REASON_KEY,
    FENCE_REASON_OWNER_EXITED,
};

/// The manifest versions a `run.json` may record and still parse.
const READABLE_VERSIONS: [f64; 5] = [1.0, 2.0, 3.0, 4.0, 5.0];

enum S {
    Str { min1: bool },
    Num,
    Int(IntRule),
    Bool,
    Enum(&'static [&'static str]),
    Version,
    Arr(Box<S>),
    Rec(Box<S>),
    Obj(Vec<Field>),
}

#[derive(Clone, Copy)]
enum IntRule {
    Any,
    Positive,
    NonNegative,
}

struct Field {
    key: &'static str,
    schema: S,
    optional: bool,
    default: Option<&'static str>,
}

fn req(key: &'static str, schema: S) -> Field {
    Field {
        key,
        schema,
        optional: false,
        default: None,
    }
}

fn opt(key: &'static str, schema: S) -> Field {
    Field {
        key,
        schema,
        optional: true,
        default: None,
    }
}

fn str1() -> S {
    S::Str { min1: true }
}

fn str0() -> S {
    S::Str { min1: false }
}

fn int(rule: IntRule) -> S {
    S::Int(rule)
}

/// One model's share of a claude step's spend (`progress.modelUsage[model]`).
fn model_usage_schema() -> S {
    S::Obj(vec![
        opt("inputTokens", S::Num),
        opt("cacheReadTokens", S::Num),
        opt("cacheWriteTokens", S::Num),
        opt("outputTokens", S::Num),
        opt("costUsd", S::Num),
    ])
}

fn step_schema() -> S {
    S::Obj(vec![
        req("id", str1()),
        Field {
            key: "kind",
            schema: S::Enum(&["agent", "command", "manual", "approval", "loop", "stages"]),
            optional: true,
            default: Some("agent"),
        },
        opt("runner", str1()),
        opt("model", str1()),
        opt("mode", S::Enum(&["interactive", "headless"])),
        opt("loopId", str1()),
        opt("stagesId", str1()),
        opt("iteration", int(IntRule::Positive)),
        opt(
            "outerLoops",
            S::Arr(Box::new(S::Obj(vec![
                req("id", str0()),
                req("iteration", int(IntRule::Positive)),
                opt("stage", str0()),
            ]))),
        ),
        opt("stage", str0()),
        opt("iterations", int(IntRule::NonNegative)),
        opt("maxIterations", int(IntRule::Positive)),
        req(
            "status",
            S::Enum(&[
                "pending",
                "running",
                "done",
                "failed",
                "interrupted",
                "disabled",
            ]),
        ),
        opt("exitCode", int(IntRule::Any)),
        opt("artifact", str0()),
        opt("verdict", S::Enum(&["pass", "fail"])),
        opt("startedAt", str0()),
        opt("endedAt", str0()),
        opt("waitedMs", S::Num),
        opt("waitingSince", str0()),
        opt("attempted", S::Bool),
        opt("sessionStarted", S::Bool),
        opt(
            "progress",
            S::Obj(vec![
                opt("turns", int(IntRule::Any)),
                opt("costUsd", S::Num),
                opt("premiumRequests", S::Num),
                opt("lastAction", str0()),
                opt("inputTokens", S::Num),
                opt("cacheReadTokens", S::Num),
                opt("cacheWriteTokens", S::Num),
                opt("outputTokens", S::Num),
                opt("modelUsage", S::Rec(Box::new(model_usage_schema()))),
            ]),
        ),
        opt("earlierCostUsd", S::Num),
        opt("extraBudgetUsd", S::Num),
        opt("total", int(IntRule::NonNegative)),
        opt("completed", int(IntRule::NonNegative)),
        opt("attempt", int(IntRule::Positive)),
        opt("maxAttempts", int(IntRule::Positive)),
        opt(
            "startedStages",
            S::Rec(Box::new(S::Obj(vec![
                req("title", str0()),
                req("index", int(IntRule::Positive)),
                opt("maxAttempts", int(IntRule::Positive)),
            ]))),
        ),
        opt("completedStages", S::Arr(Box::new(str0()))),
        opt(
            "replans",
            S::Arr(Box::new(S::Obj(vec![
                req("stageId", str0()),
                req("gate", str0()),
                req("target", str0()),
            ]))),
        ),
        opt(
            "currentStage",
            S::Obj(vec![
                req("id", str0()),
                req("title", str0()),
                req("index", int(IntRule::Positive)),
            ]),
        ),
        opt("exhausted", S::Bool),
        opt(
            "attested",
            S::Arr(Box::new(S::Obj(vec![
                req("path", str1()),
                req("sha256", str1()),
            ]))),
        ),
    ])
}

/// What a run overrode of its workflow's `mcp:` / `plugins:` restrictions.
fn restriction_overrides_schema() -> S {
    let value = || {
        S::Obj(vec![
            req("mode", S::Enum(&["all", "inherit", "allow", "deny"])),
            opt("names", S::Arr(Box::new(str0()))),
        ])
    };
    let target = || S::Obj(vec![opt("mcp", value()), opt("plugins", value())]);
    S::Obj(vec![
        opt("workflow", target()),
        opt("steps", S::Rec(Box::new(target()))),
    ])
}

fn manifest_schema() -> S {
    S::Obj(vec![
        req("version", S::Version),
        req("runId", str1()),
        req("workflow", str1()),
        req("workdir", str1()),
        opt("subdir", str1()),
        req("dryRun", S::Bool),
        opt("pid", int(IntRule::Any)),
        opt("pidScope", str0()),
        req("startedAt", str0()),
        req("updatedAt", str0()),
        opt("heartbeatAt", str0()),
        opt("leaseId", str0()),
        opt("endedAt", str0()),
        opt("waitedMs", S::Num),
        opt("waitingSince", str0()),
        opt("resumedAt", S::Arr(Box::new(str0()))),
        opt("stoppedTree", str0()),
        opt(
            "worktree",
            S::Obj(vec![
                req("path", str1()),
                req("tree", str1()),
                req("branch", str1()),
                req("base", str1()),
                req("baseSha", str1()),
                opt("continuedFrom", str1()),
            ]),
        ),
        req(
            "status",
            S::Enum(&["running", "succeeded", "failed", "cancelled", "interrupted"]),
        ),
        opt("ok", S::Bool),
        opt(
            "workflowSource",
            S::Enum(&["project", "workspace", "global"]),
        ),
        req("inputs", S::Rec(Box::new(str0()))),
        opt(
            "attachments",
            S::Arr(Box::new(S::Obj(vec![
                req("name", str1()),
                req("path", str1()),
                req("size", int(IntRule::NonNegative)),
                req("source", str1()),
            ]))),
        ),
        req("sessionIds", S::Rec(Box::new(str0()))),
        req("steps", S::Arr(Box::new(step_schema()))),
        opt(
            "manualPending",
            S::Obj(vec![req("stepId", str0()), req("title", str0())]),
        ),
        opt(
            "error",
            S::Obj(vec![
                opt("stepId", str0()),
                req("message", str0()),
                opt("reason", str0()),
            ]),
        ),
        opt("interruptedReason", str0()),
        opt("budgetUsd", S::Num),
        opt("restrictionOverrides", restriction_overrides_schema()),
        opt(
            "degradations",
            S::Arr(Box::new(S::Obj(vec![
                req("capability", str0()),
                req("reason", str0()),
                opt("stepId", str0()),
                req("at", str0()),
            ]))),
        ),
    ])
}

static MANIFEST: LazyLock<S> = LazyLock::new(manifest_schema);

/// The largest integer zod's `.int()` accepts.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

fn check(schema: &S, value: &JsValue) -> Option<JsValue> {
    match schema {
        S::Str { min1 } => {
            let s = value.as_str()?;
            (!*min1 || !s.is_empty()).then(|| value.clone())
        }
        S::Num => value.as_f64().filter(|n| n.is_finite()).map(JsValue::Num),
        S::Int(rule) => {
            let n = value.as_f64()?;
            let ok = n.fract() == 0.0
                && n.abs() <= MAX_SAFE_INTEGER
                && match rule {
                    IntRule::Any => true,
                    IntRule::Positive => n > 0.0,
                    IntRule::NonNegative => n >= 0.0,
                };
            ok.then(|| value.clone())
        }
        S::Bool => value.as_bool().map(JsValue::Bool),
        S::Enum(options) => {
            let s = value.as_str()?;
            options.contains(&s).then(|| value.clone())
        }
        S::Version => {
            let n = value.as_f64()?;
            READABLE_VERSIONS.contains(&n).then(|| value.clone())
        }
        S::Arr(item) => {
            let items = value.as_arr()?;
            items
                .iter()
                .map(|v| check(item, v))
                .collect::<Option<Vec<_>>>()
                .map(JsValue::Arr)
        }
        S::Rec(item) => {
            let o = value.as_obj()?;
            let mut out = JsObject::new();
            for (k, v) in o.iter() {
                out.set(k, check(item, v)?);
            }
            Some(JsValue::Obj(out))
        }
        S::Obj(fields) => {
            let o = value.as_obj()?;
            let mut out = JsObject::new();
            for field in fields {
                match o.get(field.key) {
                    Some(v) if !v.is_undefined() => out.set(field.key, check(&field.schema, v)?),
                    _ => match (field.default, field.optional) {
                        (Some(d), _) => out.set(field.key, d),
                        (None, true) => {}
                        (None, false) => return None,
                    },
                }
            }
            Some(JsValue::Obj(out))
        }
    }
}

/// `runManifestSchema.safeParse(json)`: the rebuilt manifest, or None when it does not parse.
pub fn parse_manifest(json: &JsValue) -> Option<JsObject> {
    match check(&MANIFEST, json)? {
        JsValue::Obj(o) => Some(o),
        _ => None,
    }
}

/// Writes `schema` as one canonical line: every key in order, whether it is optional or
/// defaulted, and every type, enum option and integer rule, so that any change to what the
/// store accepts or rebuilds changes the text.
fn describe(schema: &S, out: &mut String) {
    match schema {
        S::Str { min1: true } => out.push_str("str!"),
        S::Str { min1: false } => out.push_str("str"),
        S::Num => out.push_str("num"),
        S::Int(IntRule::Any) => out.push_str("int"),
        S::Int(IntRule::Positive) => out.push_str("int>0"),
        S::Int(IntRule::NonNegative) => out.push_str("int>=0"),
        S::Bool => out.push_str("bool"),
        S::Enum(options) => {
            out.push_str("enum(");
            out.push_str(&options.join("|"));
            out.push(')');
        }
        S::Version => out.push_str("version"),
        S::Arr(item) => {
            out.push('[');
            describe(item, out);
            out.push(']');
        }
        S::Rec(item) => {
            out.push_str("{*:");
            describe(item, out);
            out.push('}');
        }
        S::Obj(fields) => {
            out.push('{');
            for (i, field) in fields.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(field.key);
                if field.optional {
                    out.push('?');
                }
                if let Some(d) = field.default {
                    let _ = write!(out, "={d}");
                }
                out.push(':');
                describe(&field.schema, out);
            }
            out.push('}');
        }
    }
}

fn description_of(writes: u32, readable: &[f64], manifest: &S, fence: &str) -> String {
    let readable: Vec<String> = readable.iter().map(f64::to_string).collect();
    let mut out = format!("writes {writes}\nreads {}\nrun.json ", readable.join(","));
    describe(manifest, &mut out);
    out.push('\n');
    out.push_str(fence);
    out.push('\n');
    out
}

/// What [`read_fence`](crate::store::markers::read_fence) reads: a string `leaseId` (no
/// fence without one) and a `reason` that is `owner-exited` or else `lease-expired`. Built
/// from the constants `read_fence` itself uses.
fn fence_description() -> String {
    format!(
        "{FENCE_MARKER_NAME} {{{FENCE_LEASE_KEY}:str,{FENCE_REASON_KEY}?:\
         {FENCE_REASON_OWNER_EXITED}|*={FENCE_REASON_DEFAULT}}}"
    )
}

/// The reader schema as canonical text: the manifest version new runs are written at, the
/// versions a `run.json` may record, the shape [`parse_manifest`] accepts and the shape of
/// the `.fenced` marker.
#[doc(hidden)]
pub fn reader_schema_description() -> String {
    description_of(
        MANIFEST_VERSION,
        &READABLE_VERSIONS,
        &MANIFEST,
        &fence_description(),
    )
}

/// The first 16 hex digits of the SHA-256 of [`reader_schema_description`]. It changes when
/// `MANIFEST_VERSION`, the readable versions, the `run.json` shape or the fence's shape does.
#[doc(hidden)]
pub fn reader_schema_fingerprint() -> String {
    let digest = Sha256::digest(reader_schema_description().as_bytes());
    digest[..8].iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsval::{parse, stringify_compact};

    #[test]
    fn rebuilds_in_schema_order() {
        let raw = parse(
            r#"{"steps":[{"status":"done","id":"a","extra":1}],"sessionIds":{},"inputs":{"b":"1","a":"2"},
                "status":"failed","updatedAt":"u","startedAt":"s","dryRun":false,"workdir":"/w",
                "workflow":"wf","runId":"r","version":1,"runDir":"/leak"}"#,
        )
        .unwrap();
        let m = parse_manifest(&raw).unwrap();
        assert_eq!(
            stringify_compact(&m.into()),
            r#"{"version":1,"runId":"r","workflow":"wf","workdir":"/w","dryRun":false,"startedAt":"s","updatedAt":"u","status":"failed","inputs":{"b":"1","a":"2"},"sessionIds":{},"steps":[{"id":"a","kind":"agent","status":"done"}]}"#
        );
    }

    #[test]
    fn progress_keeps_its_tokens_and_old_progress_is_unchanged() {
        let with = |progress: &str| {
            format!(
                r#"{{"version":5,"runId":"r","workflow":"w","workdir":"/w","dryRun":false,"startedAt":"s","updatedAt":"u","status":"succeeded","inputs":{{}},"sessionIds":{{}},"steps":[{{"id":"a","status":"done","progress":{progress}}}]}}"#
            )
        };
        let progress_of = |json: &str| {
            let m = parse_manifest(&parse(json).unwrap()).expect(json);
            stringify_compact(m.prop("steps").as_arr().unwrap()[0].get("progress"))
        };
        let old = r#"{"turns":3,"costUsd":0.0358,"lastAction":"Write x"}"#;
        assert_eq!(progress_of(&with(old)), old);
        let tokens = r#"{"turns":1,"costUsd":0.0043,"lastAction":"Write x","inputTokens":2,"cacheReadTokens":9444,"cacheWriteTokens":21154,"outputTokens":4,"modelUsage":{"claude-haiku-4-5":{"inputTokens":2,"cacheReadTokens":9444,"cacheWriteTokens":21154,"outputTokens":4,"costUsd":0.0043}}}"#;
        assert_eq!(progress_of(&with(tokens)), tokens);
        for bad in [
            r#"{"inputTokens":"2"}"#,
            r#"{"modelUsage":{"m":{"outputTokens":"4"}}}"#,
            r#"{"modelUsage":[]}"#,
        ] {
            assert!(
                parse_manifest(&parse(&with(bad)).unwrap()).is_none(),
                "{bad}"
            );
        }
    }

    #[test]
    fn accepts_every_workflow_source_scope() {
        use crate::types::Scope;
        let ok = r#"{"version":5,"runId":"r","workflow":"w","workdir":"/w","dryRun":true,"startedAt":"s","updatedAt":"u","status":"running","inputs":{},"sessionIds":{},"steps":[]}"#;
        let with = |source: &str| {
            ok.replace(
                "\"dryRun\":true",
                &format!("\"dryRun\":true,\"workflowSource\":\"{source}\""),
            )
        };
        // Walks the variants through an exhaustive `match` with no wildcard arm: a new `Scope`
        // variant stops compiling here until it is chained in, so it cannot dodge the check.
        fn next(scope: Scope) -> Option<Scope> {
            match scope {
                Scope::Project => Some(Scope::Workspace),
                Scope::Workspace => Some(Scope::Global),
                Scope::Global => None,
            }
        }
        let mut scope = Some(Scope::Project);
        let mut seen = 0;
        while let Some(s) = scope {
            let json = with(s.as_str());
            assert!(parse_manifest(&parse(&json).unwrap()).is_some(), "{json}");
            seen += 1;
            scope = next(s);
        }
        assert_eq!(seen, 3);
        let bad = with("elsewhere");
        assert!(parse_manifest(&parse(&bad).unwrap()).is_none(), "{bad}");
    }

    #[test]
    fn refuses_bad_shapes() {
        let ok = r#"{"version":5,"runId":"r","workflow":"w","workdir":"/w","dryRun":true,"startedAt":"s","updatedAt":"u","status":"running","inputs":{},"sessionIds":{},"steps":[]}"#;
        assert!(parse_manifest(&parse(ok).unwrap()).is_some());
        for bad in [
            ok.replace("\"version\":5", "\"version\":6"),
            ok.replace(
                "\"steps\":[]",
                "\"steps\":[{\"id\":\"\",\"status\":\"done\"}]",
            ),
            ok.replace("\"dryRun\":true", "\"dryRun\":true,\"pid\":1.5"),
            ok.replace("\"dryRun\":true", "\"dryRun\":true,\"ok\":null"),
        ] {
            assert!(parse_manifest(&parse(&bad).unwrap()).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_fingerprint_is_stable_and_short() {
        let fp = reader_schema_fingerprint();
        assert_eq!(fp.len(), 16);
        assert!(
            fp.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert_eq!(fp, reader_schema_fingerprint());
        let text = reader_schema_description();
        assert!(
            text.starts_with(&format!(
                "writes {MANIFEST_VERSION}\nreads 1,2,3,4,5\nrun.json {{version:version,runId:str!,"
            )),
            "{text}"
        );
        assert!(
            text.contains(
                "kind?=agent:enum(agent|command|manual|approval|loop|stages),runner?:str!,"
            ),
            "{text}"
        );
    }

    /// Every way the reader can change shows in the description, so in the fingerprint.
    #[test]
    fn any_change_to_the_reader_changes_the_description() {
        let fence = fence_description;
        let today = description_of(MANIFEST_VERSION, &READABLE_VERSIONS, &MANIFEST, &fence());
        let changed = |mutate: fn(&mut Vec<Field>)| {
            let S::Obj(mut fields) = manifest_schema() else {
                unreachable!()
            };
            mutate(&mut fields);
            description_of(
                MANIFEST_VERSION,
                &READABLE_VERSIONS,
                &S::Obj(fields),
                &fence_description(),
            )
        };
        assert_eq!(changed(|_| {}), today);
        let variants = [
            ("a new field", changed(|f| f.push(opt("extra", str0())))),
            ("a dropped field", changed(|f| drop(f.pop()))),
            ("reordered fields", changed(|f| f.swap(0, 1))),
            (
                "an optional field made required",
                changed(|f| f[4].optional = false),
            ),
            ("a field's type", changed(|f| f[4].schema = str0())),
            (
                "an enum option",
                changed(|f| {
                    let status = f.iter_mut().find(|x| x.key == "status").unwrap();
                    status.schema = S::Enum(&["running", "succeeded"]);
                }),
            ),
            (
                "a nested field",
                changed(|f| {
                    let steps = f.iter_mut().find(|x| x.key == "steps").unwrap();
                    steps.schema = S::Arr(Box::new(S::Obj(vec![req("id", str1())])));
                }),
            ),
            ("a default", changed(|f| f[1].default = Some("x"))),
            (
                "the version written",
                description_of(
                    MANIFEST_VERSION + 1,
                    &READABLE_VERSIONS,
                    &MANIFEST,
                    &fence(),
                ),
            ),
            (
                "the versions read",
                description_of(
                    MANIFEST_VERSION,
                    &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
                    &MANIFEST,
                    &fence(),
                ),
            ),
            (
                "the fence's shape",
                description_of(
                    MANIFEST_VERSION,
                    &READABLE_VERSIONS,
                    &MANIFEST,
                    &fence().replace("leaseId", "lease"),
                ),
            ),
        ];
        for (what, text) in variants {
            assert_ne!(text, today, "{what}");
        }
    }

    /// The fence's description names the keys `write_fence` writes and the reasons
    /// `read_fence` tells apart, so the fingerprint covers what is really on disk.
    #[test]
    fn the_fence_description_matches_its_reader() {
        use crate::store::markers::{RunFence, read_fence, write_fence};
        assert_eq!(
            fence_description(),
            ".fenced {leaseId:str,reason?:owner-exited|*=lease-expired}"
        );
        assert!(reader_schema_description().ends_with(&format!("\n{}\n", fence_description())));
        let dir = tempfile::tempdir().unwrap();
        for reason in [FENCE_REASON_OWNER_EXITED, FENCE_REASON_DEFAULT] {
            let fence = RunFence {
                lease_id: "L".into(),
                reason: reason.into(),
            };
            write_fence(dir.path(), &fence).unwrap();
            let raw = parse(&std::fs::read_to_string(dir.path().join(FENCE_MARKER_NAME)).unwrap())
                .unwrap();
            let keys: Vec<&str> = raw.as_obj().unwrap().keys().collect();
            assert_eq!(keys, [FENCE_LEASE_KEY, FENCE_REASON_KEY]);
            assert_eq!(read_fence(dir.path()), Some(fence));
        }
        // Any other reason, or none, reads as the default; no lease id, no fence.
        for (body, read) in [
            (
                r#"{"leaseId":"L","reason":"x"}"#,
                Some(FENCE_REASON_DEFAULT),
            ),
            (r#"{"leaseId":"L"}"#, Some(FENCE_REASON_DEFAULT)),
            (r#"{"reason":"owner-exited"}"#, None),
            (r#"{"leaseId":1}"#, None),
        ] {
            std::fs::write(dir.path().join(FENCE_MARKER_NAME), body).unwrap();
            assert_eq!(
                read_fence(dir.path()).map(|f| f.reason),
                read.map(str::to_string),
                "{body}"
            );
        }
    }
}
