//! `whiphand report` end to end, through the built binary, over `run.json`
//! files the real journal (`RunJournal`) writes from engine events, so the
//! rows are what a run leaves on disk.

mod report {
    use std::path::PathBuf;
    use std::process::{Command, Output, Stdio};
    use std::sync::Arc;
    use std::time::Duration;

    use tempfile::TempDir;
    use whiphand_core::jsval::{self, JsObject, ObjExt};
    use whiphand_core::obj;
    use whiphand_core::store::journal::{JournalInit, JournalOptions, RunJournal};
    use whiphand_core::store::schema::parse_manifest;
    use whiphand_core::time::now_ms;

    const DAY_MS: f64 = 86_400_000.0;

    struct Ws {
        home: TempDir,
        ws: TempDir,
    }

    struct Out(Output);

    impl Out {
        fn code(&self) -> i32 {
            self.0.status.code().unwrap_or(-1)
        }
        fn stdout(&self) -> String {
            String::from_utf8_lossy(&self.0.stdout).into_owned()
        }
        fn stderr(&self) -> String {
            String::from_utf8_lossy(&self.0.stderr).into_owned()
        }
    }

    fn opts(days_ago: f64) -> JournalOptions {
        let at = now_ms() - days_ago * DAY_MS;
        JournalOptions {
            heartbeat_interval: Duration::from_secs(3600),
            clock: Arc::new(move || at),
            ..JournalOptions::default()
        }
    }

    /// One run being written: events go through the real journal.
    struct Run(RunJournal);

    impl Run {
        fn ev(&self, event: JsObject) -> &Self {
            self.0.record(&event);
            self
        }

        fn start(&self, id: &str, kind: &str, frame: JsObject) -> &Self {
            let mut e = obj! { "type" => "step:start", "stepId" => id, "kind" => kind };
            e.assign(&frame);
            self.ev(e)
        }

        fn usage(&self, id: &str, json: &str) -> &Self {
            self.ev(obj! { "type" => "step:spawn", "stepId" => id, "phase" => "main", "spec" => obj! {} });
            let mut p = jsval::parse(json).unwrap().as_obj().unwrap().clone();
            p.set("kind", "usage");
            self.ev(obj! { "type" => "step:progress", "stepId" => id, "progress" => p })
        }

        fn done(&self, id: &str, code: u32) -> &Self {
            self.ev(obj! { "type" => "step:done", "stepId" => id, "exitCode" => code })
        }

        fn verdict(&self, id: &str, v: &str) -> &Self {
            self.ev(obj! { "type" => "step:verdict", "stepId" => id, "verdict" => v })
        }

        fn finish(&self) {
            self.ev(obj! { "type" => "run:done", "ok" => true });
            self.0.flush().unwrap();
            self.0.close();
        }
    }

    fn stage(id: &str, attempt: u32) -> JsObject {
        obj! { "loopId" => "build", "iteration" => attempt, "stage" => id }
    }

    fn round(n: u32) -> JsObject {
        obj! { "loopId" => "ci-loop", "iteration" => n }
    }

    impl Ws {
        fn new() -> Self {
            let ws = Ws {
                home: tempfile::tempdir().unwrap(),
                ws: tempfile::tempdir().unwrap(),
            };
            std::fs::create_dir_all(ws.runs()).unwrap();
            ws
        }

        fn runs(&self) -> PathBuf {
            self.ws.path().join(".whiphand/runs")
        }

        fn journal(&self, run_id: &str, workflow: &str, days_ago: f64, dry: bool) -> Run {
            let run_dir = self.runs().join(run_id);
            std::fs::create_dir_all(&run_dir).unwrap();
            Run(RunJournal::create(
                JournalInit {
                    run_dir,
                    run_id: run_id.into(),
                    workflow: workflow.into(),
                    workdir: self.ws.path().to_string_lossy().into_owned(),
                    dry_run: dry,
                    ..JournalInit::default()
                },
                opts(days_ago),
            ))
        }

        /// Continues a stopped run the way a resume does.
        fn reopen(&self, run_id: &str, days_ago: f64) -> Run {
            let run_dir = self.runs().join(run_id);
            let text = std::fs::read_to_string(run_dir.join("run.json")).unwrap();
            let manifest = parse_manifest(&jsval::parse(&text).unwrap()).unwrap();
            Run(RunJournal::reopen(
                &run_dir,
                &manifest,
                None,
                opts(days_ago),
            ))
        }

        fn write(&self, rel: &str, text: &str) {
            let path = self.runs().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn report(&self, args: &[&str]) -> Out {
            let ws = self.ws.path().to_string_lossy().into_owned();
            let out = Command::new(env!("CARGO_BIN_EXE_whiphand"))
                .arg("report")
                .args(args)
                .args(["-C", &ws])
                .env("WHIPHAND_CONFIG_HOME", self.home.path())
                .stdin(Stdio::null())
                .output()
                .unwrap();
            Out(out)
        }
    }

    /// Three `develop` runs (one staged with a retried stage and a sent-back
    /// gate, a CI loop of two rounds; one resumed; one with no usage at all),
    /// an `iterate` run 30 days old, a dry run and a malformed `run.json`.
    fn fixture() -> Ws {
        let ws = Ws::new();

        let a = ws.journal("20261201-100000-aaaa", "develop", 1.0, false);
        a.start("plan", "agent", obj! {})
            .usage(
                "plan",
                r#"{"turns":3,"costUsd":0.5,"inputTokens":100,"outputTokens":20,"cacheReadTokens":1000,"cacheWriteTokens":50}"#,
            )
            .done("plan", 0);
        a.ev(obj! { "type" => "stages:start", "id" => "build", "total" => 1u32 });
        for attempt in 1..=2 {
            a.start("execute", "agent", stage("s1", attempt))
                .usage("execute", r#"{"turns":1,"costUsd":0.25,"outputTokens":10}"#)
                .done("execute", 0);
            a.start("review-gate", "approval", stage("s1", attempt))
                .done("review-gate", 0)
                .verdict("review-gate", if attempt == 1 { "fail" } else { "pass" });
        }
        a.ev(obj! { "type" => "stages:done", "id" => "build", "completed" => 1u32 });
        a.ev(obj! { "type" => "loop:start", "loopId" => "ci-loop", "maxIterations" => 3u32 });
        for (n, cost) in [(1u32, "0.1"), (2, "0.2")] {
            a.ev(obj! { "type" => "loop:iteration", "loopId" => "ci-loop", "iteration" => n, "maxIterations" => 3u32 });
            a.start("ci-fix", "agent", round(n))
                .usage("ci-fix", &format!(r#"{{"costUsd":{cost}}}"#))
                .done("ci-fix", 0);
        }
        a.ev(obj! { "type" => "loop:done", "loopId" => "ci-loop", "iterations" => 2u32, "passed" => true });
        a.finish();

        // Stopped mid-step, then resumed: the step runs again.
        let b = ws.journal("20261202-100000-bbbb", "develop", 0.9, false);
        b.start("plan", "agent", obj! {})
            .usage("plan", r#"{"turns":1,"costUsd":0.3}"#);
        // Progress alone does not rewrite run.json; the next event does.
        b.ev(obj! { "type" => "guard:warning", "message" => "x" });
        b.0.flush().unwrap();
        b.0.close();
        let b = ws.reopen("20261202-100000-bbbb", 0.8);
        b.start("plan", "agent", obj! {})
            .usage("plan", r#"{"turns":2,"costUsd":0.2}"#)
            .done("plan", 0);
        b.finish();

        // Another runner, or a run from before usage was recorded.
        let c = ws.journal("20261203-100000-cccc", "develop", 0.5, false);
        c.start("plan", "agent", obj! {}).done("plan", 0);
        c.start("gate", "approval", obj! {}).done("gate", 1);
        c.finish();

        let d = ws.journal("20261101-100000-dddd", "iterate", 30.0, false);
        d.start("draft", "agent", obj! {})
            .usage("draft", r#"{"turns":4,"costUsd":1,"inputTokens":7}"#)
            .done("draft", 0);
        d.finish();

        let dry = ws.journal("20261204-100000-eeee", "develop", 0.1, true);
        dry.start("plan", "agent", obj! {}).done("plan", 0);
        dry.finish();

        ws.write("20261205-100000-ffff/run.json", "{ not json");
        ws
    }

    const HEADER: &str = "workflow,step,kind,runs,spawns,usage_reported,retries,gate_rejections,fix_rounds,cost_usd,turns,input_tokens,output_tokens,cache_read_tokens,cache_write_tokens\n";

    #[test]
    fn csv_aggregates_every_run_per_workflow_and_step() {
        let ws = fixture();
        let out = ws.report(&["--csv"]);
        assert_eq!(out.code(), 0, "{}", out.stderr());
        let want = format!(
            "{HEADER}\
             develop,plan,agent,3,4,3,1,0,,1,5,100,20,1000,50\n\
             develop,execute,agent,1,2,2,1,0,,0.5,2,,20,,\n\
             develop,review-gate,approval,1,2,0,1,1,,,,,,,\n\
             develop,ci-loop,loop,1,,,,,1,,,,,,\n\
             develop,ci-fix,agent,1,2,2,0,0,,0.3,,,,,\n\
             develop,gate,approval,1,1,0,0,1,,,,,,,\n\
             iterate,draft,agent,1,1,1,0,0,,1,4,7,,,\n"
        );
        assert_eq!(out.stdout(), want);
    }

    #[test]
    fn a_malformed_run_json_is_skipped_with_a_warning() {
        let ws = fixture();
        ws.write("20261206-100000-gggg/notes.txt", "no manifest here");
        let out = ws.report(&[]);
        assert_eq!(out.code(), 0, "{}", out.stderr());
        let err = out.stderr();
        assert!(
            err.contains("skipped run 20261205-100000-ffff: run.json is not valid JSON"),
            "{err}"
        );
        assert!(
            err.contains("skipped run 20261206-100000-gggg: no run.json"),
            "{err}"
        );
    }

    #[test]
    fn workflow_keeps_one_workflows_runs() {
        let ws = fixture();
        let out = ws.report(&["--workflow", "iterate", "--csv"]);
        assert_eq!(out.code(), 0, "{}", out.stderr());
        assert_eq!(
            out.stdout(),
            format!("{HEADER}iterate,draft,agent,1,1,1,0,0,,1,4,7,,,\n")
        );
    }

    #[test]
    fn since_takes_an_age_or_a_date() {
        let ws = fixture();
        let recent = ws.report(&["--since", "7d", "--csv"]).stdout();
        assert!(recent.contains("develop,plan"), "{recent}");
        assert!(!recent.contains("iterate"), "{recent}");
        let all = ws.report(&["--since", "2000-01-01", "--csv"]).stdout();
        assert!(all.contains("iterate,draft"), "{all}");
        let none = ws.report(&["--since", "2999-01-01", "--csv"]).stdout();
        assert_eq!(none, HEADER);
        let bad = ws.report(&["--since", "last week"]);
        assert_eq!(bad.code(), 2);
        assert!(bad.stderr().contains("--since"), "{}", bad.stderr());
    }

    #[test]
    fn the_table_marks_unreported_figures_and_totals_the_rest() {
        let ws = fixture();
        let out = ws.report(&["--workflow", "develop"]);
        assert_eq!(out.code(), 0, "{}", out.stderr());
        let text = out.stdout();
        let line = |step: &str| {
            text.lines()
                .find(|l| l.split_whitespace().nth(1) == Some(step))
                .unwrap_or_else(|| panic!("no line for {step}:\n{text}"))
                .split_whitespace()
                .collect::<Vec<_>>()
        };
        assert_eq!(
            line("plan"),
            [
                "develop", "plan", "agent", "3", "4", "1", "0", "$1.00*", "5*", "100*", "20*",
                "1k*", "50*"
            ]
        );
        // Every row of execute reported cost, turns and output: no mark there.
        assert_eq!(
            line("execute"),
            [
                "develop", "execute", "agent", "1", "2", "1", "0", "$0.50", "2", "—", "20", "—",
                "—"
            ]
        );
        assert_eq!(
            line("gate"),
            [
                "develop", "gate", "approval", "1", "1", "0", "1", "—", "—", "—", "—", "—", "—"
            ]
        );
        assert_eq!(
            line("ci-loop"),
            [
                "develop", "ci-loop", "loop", "1", "1", "—", "—", "—", "—", "—", "—"
            ]
        );
        let total: Vec<&str> = text
            .lines()
            .find(|l| l.starts_with("total"))
            .unwrap()
            .split_whitespace()
            .collect();
        assert_eq!(
            total,
            [
                "total", "3", "11", "3", "2", "1", "$1.80*", "7*", "100*", "40*", "1k*", "50*"
            ]
        );
        assert!(text.contains("— not reported"), "{text}");
        assert!(
            text.contains("* reported by only some of the step's executions\n"),
            "{text}"
        );
        // Run B's plan was resumed.
        assert!(
            text.contains(
                "turns and tokens: latest attempt of a resumed step; cost: every attempt\n"
            ),
            "{text}"
        );
        // One complete, never-resumed step: neither footnote.
        let plain = ws.report(&["--workflow", "iterate"]).stdout();
        assert!(plain.contains("$1.00 "), "{plain}");
        assert!(!plain.contains('*'), "{plain}");
        assert!(!plain.contains("latest attempt"), "{plain}");
    }

    #[test]
    fn no_runs_is_not_an_error() {
        let ws = Ws::new();
        let out = ws.report(&[]);
        assert_eq!(out.code(), 0, "{}", out.stderr());
        assert_eq!(out.stdout(), "No runs to report.\n");
        assert_eq!(ws.report(&["--csv"]).stdout(), HEADER);
    }
}
