//! `whiphand check-stage` end to end, through the built binary, in real git
//! repositories. The parsing and scope rules are unit-tested in
//! `whiphand_core::stage_check`; these cover the I/O around them. Tests that
//! run a Verify command need a POSIX shell and are Unix-only; the rest use an
//! empty Verify block and run everywhere.

mod check_stage {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};

    use tempfile::TempDir;

    struct Repo {
        dir: TempDir,
    }

    struct Out(Output);

    impl Out {
        fn code(&self) -> i32 {
            self.0.status.code().unwrap_or(-1)
        }
        fn stdout(&self) -> String {
            String::from_utf8_lossy(&self.0.stdout).into_owned()
        }
        fn all(&self) -> String {
            format!(
                "{}\n--- stderr\n{}",
                self.stdout(),
                String::from_utf8_lossy(&self.0.stderr)
            )
        }
    }

    const RUN: &str = ".whiphand/runs/r1";

    impl Repo {
        /// A repository with one commit holding `src/lib.rs` and `README.md`.
        fn new() -> Self {
            let repo = Repo {
                dir: tempfile::tempdir().unwrap(),
            };
            repo.git(&["init", "-q"]);
            repo.write("src/lib.rs", "pub fn a() {}\n");
            repo.write("README.md", "# x\n");
            repo.git(&["add", "-A"]);
            repo.git(&["commit", "-q", "-m", "init"]);
            std::fs::create_dir_all(repo.run_dir().join("plans")).unwrap();
            repo
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn run_dir(&self) -> PathBuf {
            self.path().join(RUN)
        }

        fn git(&self, args: &[&str]) {
            let out = Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.com",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "init.defaultBranch=main",
                ])
                .args(args)
                .current_dir(self.path())
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
        }

        fn write(&self, rel: &str, text: &str) -> PathBuf {
            let path = self.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }

        fn stage(&self, id: &str, files: &str, verify: &str) -> PathBuf {
            self.write(
                &format!("{RUN}/plans/{id}.md"),
                &format!(
                    "# Stage {id}\n## Goal\nWhy.\n## Files\n{files}\n## Verify\n```sh\n{verify}```\n## Acceptance criteria\n- it works\n"
                ),
            )
        }

        fn report(&self, changed: &str, deviations: &str) -> PathBuf {
            self.write(
                &format!("{RUN}/execute-report.md"),
                &format!(
                    "## Changed\n{changed}\n## Verified\nran it\n## Deviations from the plan\n{deviations}\n"
                ),
            )
        }

        /// `whiphand check-stage <args>` from the repository, none of a
        /// surrounding run's variables leaking in.
        fn cmd(&self, args: &[&str]) -> Command {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_whiphand"));
            cmd.arg("check-stage")
                .args(args)
                .current_dir(self.path())
                .stdin(Stdio::null());
            for key in [
                "WHIPHAND_RUN_DIR",
                "WHIPHAND_STAGE_PATH",
                "WHIPHAND_ARTIFACT_EXECUTE",
                "WHIPHAND_WORKDIR",
            ] {
                cmd.env_remove(key);
            }
            cmd
        }

        fn run(&self, args: &[&str]) -> Out {
            Out(self.cmd(args).output().unwrap())
        }

        fn collect(&self) -> Out {
            let run_dir = self.run_dir();
            self.run(&["--collect", "--run-dir", run_dir.to_str().unwrap()])
        }

        fn check(&self, stage: &Path) -> Out {
            let run_dir = self.run_dir();
            let report = self.run_dir().join("execute-report.md");
            self.run(&[
                stage.to_str().unwrap(),
                "--report",
                report.to_str().unwrap(),
                "--run-dir",
                run_dir.to_str().unwrap(),
            ])
        }
    }

    fn failures(out: &Out) -> Vec<String> {
        out.stdout()
            .lines()
            .filter_map(|l| l.strip_prefix("[FAIL] ").map(str::to_string))
            .collect()
    }

    // ------------------------------------------------------------ --collect

    #[test]
    fn collect_fails_without_stage_files() {
        let repo = Repo::new();
        let out = repo.collect();
        assert_eq!(out.code(), 1, "{}", out.all());
        assert!(out.stdout().contains("no stage files in"), "{}", out.all());
        assert!(out.stdout().trim_end().ends_with("VERDICT: FAIL"));
        assert!(!repo.run_dir().join("verify.lock").exists());
    }

    #[test]
    fn collect_without_a_run_folder_is_a_usage_error() {
        let repo = Repo::new();
        let out = repo.run(&["--collect"]);
        assert_eq!(out.code(), 2, "{}", out.all());
        assert!(out.all().contains("--run-dir"), "{}", out.all());
    }

    #[test]
    fn collect_writes_verify_md_and_the_lock() {
        let repo = Repo::new();
        let api = repo.stage(
            "01-api",
            "- src/lib.rs",
            "cargo test -p api\nnpm run lint\n",
        );
        repo.stage("02-ui", "src/ui/**", "");
        let out = repo.collect();
        assert_eq!(out.code(), 0, "{}", out.all());
        let md = std::fs::read_to_string(repo.run_dir().join("verify.md")).unwrap();
        assert!(out.stdout().contains(&md), "{}", out.all());
        assert!(
            md.contains("## 01-api: Stage 01-api\n\nFrom `plans/01-api.md`.\n\n```sh\ncargo test -p api\nnpm run lint\n```\n"),
            "{md}"
        );
        assert!(
            md.contains("## 02-ui: Stage 02-ui\n\nFrom `plans/02-ui.md`.\n\nNo commands.\n"),
            "{md}"
        );
        let lock: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(repo.run_dir().join("verify.lock")).unwrap(),
        )
        .unwrap();
        assert_eq!(lock["version"], 1);
        assert_eq!(lock["stages"][0]["id"], "01-api");
        assert_eq!(lock["stages"][0]["file"], "01-api.md");
        assert_eq!(
            lock["stages"][0]["commands"],
            serde_json::json!(["cargo test -p api", "npm run lint"])
        );
        assert_eq!(
            lock["stages"][0]["sha256"],
            whiphand_core::stage_check::sha256_hex(&std::fs::read(api).unwrap())
        );
        assert_eq!(lock["stages"][1]["commands"], serde_json::json!([]));
        assert!(out.stdout().trim_end().ends_with("VERDICT: PASS"));
    }

    #[test]
    fn collect_reports_every_unreadable_stage_file_and_leaves_no_lock() {
        let repo = Repo::new();
        repo.stage("01-ok", "src/lib.rs", "make\n");
        assert_eq!(repo.collect().code(), 0);
        assert!(repo.run_dir().join("verify.lock").exists());
        repo.write(
            &format!("{RUN}/plans/02-bad.md"),
            "# Bad\n## Files\nsrc/a.rs (new)\n## Verify\nRun make.\n",
        );
        repo.write(&format!("{RUN}/plans/03-worse.md"), "# Worse\n## Goal\nx\n");
        let out = repo.collect();
        assert_eq!(out.code(), 1, "{}", out.all());
        let text = out.stdout();
        for want in [
            "02-bad.md: ## Files, line 3:",
            "02-bad.md: ## Verify, line 5: text outside",
            "03-worse.md: ## Files: missing",
            "03-worse.md: ## Verify: missing",
            "2 stage files of 3 cannot be read",
        ] {
            assert!(text.contains(want), "{want}\n{}", out.all());
        }
        assert!(!repo.run_dir().join("verify.lock").exists());
        assert!(!repo.run_dir().join("verify.md").exists());
    }

    #[test]
    fn collect_reads_crlf_stage_files() {
        let repo = Repo::new();
        repo.write(
            &format!("{RUN}/plans/01-win.md"),
            "# Win\r\n## Files\r\n- src\\lib.rs\r\n## Verify\r\n```sh\r\ncargo test\r\n```\r\n",
        );
        let out = repo.collect();
        assert_eq!(out.code(), 0, "{}", out.all());
        let lock = std::fs::read_to_string(repo.run_dir().join("verify.lock")).unwrap();
        assert!(lock.contains("\"cargo test\""), "{lock}");
    }

    // ------------------------------------------------------------ the checks

    /// A stage over `src/lib.rs` with no Verify commands, collected.
    fn approved(repo: &Repo) -> PathBuf {
        let stage = repo.stage("01-api", "- src/lib.rs", "");
        let out = repo.collect();
        assert_eq!(out.code(), 0, "{}", out.all());
        stage
    }

    #[test]
    fn a_clean_stage_passes() {
        let repo = Repo::new();
        let stage = approved(&repo);
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.report("- src/lib.rs", "None.");
        let out = repo.check(&stage);
        assert_eq!(out.code(), 0, "{}", out.all());
        let text = out.stdout();
        assert!(
            text.contains("[ok] diff: 1 changed path against HEAD"),
            "{text}"
        );
        assert!(
            text.contains("[ok] scope: 1 path within ## Files"),
            "{text}"
        );
        assert!(
            text.contains("[ok] changed: ## Changed matches the diff"),
            "{text}"
        );
        assert!(
            text.contains("[ok] stage file: 01-api.md is as approved"),
            "{text}"
        );
        assert!(
            text.contains("[ok] verify: the stage has no Verify commands"),
            "{text}"
        );
        assert!(text.trim_end().ends_with("VERDICT: PASS"), "{text}");
    }

    #[test]
    fn an_empty_diff_fails() {
        let repo = Repo::new();
        let stage = approved(&repo);
        repo.report("", "None.");
        let out = repo.check(&stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        assert_eq!(
            failures(&out),
            ["diff: the stage changed nothing: no tracked or untracked changes outside .whiphand"]
        );
    }

    #[test]
    fn an_out_of_scope_path_passes_only_when_deviations_name_it() {
        let repo = Repo::new();
        let stage = approved(&repo);
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.write("docs/api.md", "new\n");
        repo.report(
            "- src/lib.rs\n- docs/api.md",
            "- `docs/api.md`: the API needed a page.",
        );
        let explained = repo.check(&stage);
        assert_eq!(explained.code(), 0, "{}", explained.all());
        assert!(
            explained
                .stdout()
                .contains("[explained] scope: docs/api.md is outside ## Files"),
            "{}",
            explained.all()
        );

        repo.report("- src/lib.rs\n- docs/api.md", "None.");
        let unexplained = repo.check(&stage);
        assert_eq!(unexplained.code(), 1, "{}", unexplained.all());
        assert_eq!(
            failures(&unexplained),
            [
                "scope: docs/api.md is outside ## Files, and not named under the report's ## Deviations from the plan"
            ]
        );
    }

    #[test]
    fn changed_is_compared_with_the_diff_both_ways() {
        let repo = Repo::new();
        let stage = repo.stage("01-api", "src/**", "");
        assert_eq!(repo.collect().code(), 0);
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.write("src/new.rs", "new\n");
        repo.report("- src/lib.rs\n- src/gone.rs", "None.");
        let out = repo.check(&stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        assert_eq!(
            failures(&out),
            [
                "changed: src/new.rs changed but is not listed under ## Changed",
                "changed: src/gone.rs is listed under ## Changed but did not change",
            ]
        );
    }

    #[test]
    fn a_stage_file_edited_after_approval_fails() {
        let repo = Repo::new();
        let stage = approved(&repo);
        repo.stage("01-api", "- src/lib.rs\n- src/**", "");
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.report("- src/lib.rs", "None.");
        let out = repo.check(&stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        let f = failures(&out);
        assert_eq!(f.len(), 1, "{}", out.all());
        assert!(
            f[0].starts_with(
                "stage file: 01-api.md changed after its Verify commands were approved"
            ),
            "{}",
            out.all()
        );
    }

    #[test]
    fn a_stage_the_lock_does_not_hold_fails() {
        let repo = Repo::new();
        repo.stage("00-other", "x", "");
        assert_eq!(repo.collect().code(), 0);
        let stage = repo.stage("01-api", "- src/lib.rs", "");
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.report("- src/lib.rs", "None.");
        let out = repo.check(&stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        assert_eq!(
            failures(&out),
            [
                "stage file: stage 01-api is not in verify.lock: its Verify commands were never approved"
            ]
        );
    }

    fn errors(out: &Out) -> Vec<String> {
        out.stdout()
            .lines()
            .filter_map(|l| l.strip_prefix("[ERROR] ").map(str::to_string))
            .collect()
    }

    #[test]
    fn miswiring_exits_2_and_checks_nothing() {
        let repo = Repo::new();
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        let report = repo.report("- src/lib.rs", "None.");
        let report = report.to_str().unwrap();

        // A stage but no lock.
        let stage = repo.stage("01-api", "- src/lib.rs", "");
        let out = repo.check(&stage);
        assert_eq!(out.code(), 2, "{}", out.all());
        assert!(
            errors(&out)[0].starts_with("no verify.lock at"),
            "{}",
            out.all()
        );
        assert!(!out.stdout().contains("[ok] diff"), "{}", out.all());
        assert!(out.stdout().trim_end().ends_with("VERDICT: FAIL"));

        // A stage but no run folder.
        let out = repo.run(&[stage.to_str().unwrap(), "--report", report]);
        assert_eq!(out.code(), 2, "{}", out.all());
        assert!(
            errors(&out)[0].starts_with("no run folder"),
            "{}",
            out.all()
        );

        // A stage file that is not there.
        assert_eq!(repo.collect().code(), 0);
        let gone = repo.run_dir().join("plans/09-gone.md");
        let run_dir = repo.run_dir();
        let out = repo.run(&[
            gone.to_str().unwrap(),
            "--report",
            report,
            "--run-dir",
            run_dir.to_str().unwrap(),
        ]);
        assert_eq!(out.code(), 2, "{}", out.all());
        assert!(
            errors(&out)[0].starts_with("cannot read the stage file"),
            "{}",
            out.all()
        );

        // --require-stage with no stage: a wiring error, not a pass.
        let out = repo.run(&["--report", report, "--require-stage"]);
        assert_eq!(out.code(), 2, "{}", out.all());
        assert!(errors(&out)[0].contains("--require-stage"), "{}", out.all());
        let out = repo.run(&["--report", report]);
        assert_eq!(out.code(), 0, "{}", out.all());

        // --approved-by naming a step run.json does not have.
        std::fs::write(run_dir.join("run.json"), r#"{"steps":[]}"#).unwrap();
        let out = repo.run(&[
            stage.to_str().unwrap(),
            "--report",
            report,
            "--run-dir",
            run_dir.to_str().unwrap(),
            "--approved-by",
            "approve-verify",
        ]);
        assert_eq!(out.code(), 2, "{}", out.all());
        assert!(
            errors(&out)[0].contains("records no step 'approve-verify'"),
            "{}",
            out.all()
        );
    }

    #[test]
    fn a_literal_path_with_glob_characters_is_in_scope() {
        let repo = Repo::new();
        let stage = repo.stage("01-page", "- app/[id]/page.tsx", "");
        assert_eq!(repo.collect().code(), 0);
        repo.write("app/[id]/page.tsx", "x\n");
        repo.report("- app/[id]/page.tsx", "None.");
        let out = repo.check(&stage);
        assert_eq!(out.code(), 0, "{}", out.all());
    }

    #[test]
    fn collect_refuses_a_heredoc() {
        let repo = Repo::new();
        repo.stage("01-api", "- src/lib.rs", "cat <<EOF > x\nhi\nEOF\n");
        let out = repo.collect();
        assert_eq!(out.code(), 1, "{}", out.all());
        assert!(out.stdout().contains("heredoc"), "{}", out.all());
        assert!(!repo.run_dir().join("verify.lock").exists());
    }

    // ------------------------------------------------------------ --approved-by

    /// A run.json whose `approve-verify` row attested the lock as it is now.
    fn attest_lock(repo: &Repo) {
        let lock = repo.run_dir().join("verify.lock");
        let sha = whiphand_core::stage_check::sha256_hex(&std::fs::read(&lock).unwrap());
        let manifest = serde_json::json!({
            "steps": [
                { "id": "approve-verify", "kind": "approval", "status": "done", "iteration": 1 },
                {
                    "id": "approve-verify", "kind": "approval", "status": "done", "iteration": 2,
                    "attested": [{ "path": lock.to_string_lossy().replace('\\', "/"), "sha256": sha }]
                },
            ]
        });
        std::fs::write(repo.run_dir().join("run.json"), manifest.to_string()).unwrap();
    }

    fn check_approved(repo: &Repo, stage: &Path) -> Out {
        let run_dir = repo.run_dir();
        let report = repo.run_dir().join("execute-report.md");
        repo.run(&[
            stage.to_str().unwrap(),
            "--report",
            report.to_str().unwrap(),
            "--run-dir",
            run_dir.to_str().unwrap(),
            "--approved-by",
            "approve-verify",
            "--require-stage",
        ])
    }

    #[test]
    fn an_untouched_approved_lock_passes() {
        let repo = Repo::new();
        let stage = approved(&repo);
        attest_lock(&repo);
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.report("- src/lib.rs", "None.");
        let out = check_approved(&repo, &stage);
        assert_eq!(out.code(), 0, "{}", out.all());
        assert!(
            out.stdout()
                .contains("[ok] approval: verify.lock is what step 'approve-verify' approved"),
            "{}",
            out.all()
        );
    }

    #[test]
    fn recollecting_after_approval_fails_on_the_approval() {
        let repo = Repo::new();
        let stage = repo.stage("01-api", "- src/lib.rs", "true\n");
        assert_eq!(repo.collect().code(), 0);
        attest_lock(&repo);
        // The executor rewrites its Verify and the lock with it.
        repo.stage("01-api", "- src/lib.rs", "echo rewritten\n");
        assert_eq!(repo.collect().code(), 0);
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.report("- src/lib.rs", "None.");
        let out = check_approved(&repo, &stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        let f = failures(&out);
        assert_eq!(f.len(), 1, "{}", out.all());
        assert!(
            f[0].starts_with(
                "approval: verify.lock changed after step 'approve-verify' approved it"
            ),
            "{}",
            out.all()
        );
    }

    #[test]
    fn commands_from_an_unapproved_lock_never_run() {
        let repo = Repo::new();
        let stage = repo.stage("01-api", "- src/lib.rs", "true\n");
        assert_eq!(repo.collect().code(), 0);
        attest_lock(&repo);
        // The executor rewrites its Verify to a command of its choosing.
        repo.stage("01-api", "- src/lib.rs", "touch ran-unapproved\n");
        assert_eq!(repo.collect().code(), 0);
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.report("- src/lib.rs", "None.");
        let out = check_approved(&repo, &stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        assert!(
            out.stdout()
                .contains("[skipped] verify: the lock is not the approved one"),
            "{}",
            out.all()
        );
        assert!(
            !out.stdout().contains("touch ran-unapproved"),
            "{}",
            out.all()
        );
        assert!(!repo.path().join("ran-unapproved").exists());
    }

    #[test]
    fn a_hand_edited_lock_fails_on_the_approval() {
        let repo = Repo::new();
        let stage = repo.stage("01-api", "- src/lib.rs", "false\n");
        assert_eq!(repo.collect().code(), 0);
        attest_lock(&repo);
        let lock = repo.run_dir().join("verify.lock");
        let text = std::fs::read_to_string(&lock).unwrap();
        std::fs::write(&lock, text.replace("\"false\"", "\"true\"")).unwrap();
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.report("- src/lib.rs", "None.");
        let out = check_approved(&repo, &stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        assert!(
            failures(&out)[0].starts_with("approval: verify.lock changed"),
            "{}",
            out.all()
        );
    }

    #[test]
    fn a_gate_that_attested_nothing_has_not_approved() {
        let repo = Repo::new();
        let stage = approved(&repo);
        std::fs::write(
            repo.run_dir().join("run.json"),
            r#"{"steps":[{"id":"approve-verify","kind":"approval","status":"done"}]}"#,
        )
        .unwrap();
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.report("- src/lib.rs", "None.");
        let out = check_approved(&repo, &stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        assert!(
            failures(&out)[0]
                .starts_with("approval: the latest answer to 'approve-verify' was not an approval"),
            "{}",
            out.all()
        );
    }

    #[test]
    fn a_later_unapproved_answer_voids_an_earlier_approval() {
        let repo = Repo::new();
        let stage = approved(&repo);
        attest_lock(&repo);
        // The gate is answered again (say, retried in a loop) and not approved.
        let path = repo.run_dir().join("run.json");
        let mut manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        manifest["steps"].as_array_mut().unwrap().push(serde_json::json!(
            { "id": "approve-verify", "kind": "approval", "status": "done", "iteration": 3, "verdict": "fail" }
        ));
        std::fs::write(&path, manifest.to_string()).unwrap();
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.report("- src/lib.rs", "None.");
        let out = check_approved(&repo, &stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        let f = failures(&out);
        assert_eq!(f.len(), 1, "{}", out.all());
        assert!(
            f[0].starts_with("approval: the latest answer to 'approve-verify' was not an approval"),
            "{}",
            out.all()
        );
    }

    // ------------------------------------------------------------ attest: through a real run

    /// `whiphand run <workflow> --yes` in the repository, with its own config home.
    fn run_workflow(repo: &Repo, home: &Path, yaml: &str) -> (Out, PathBuf) {
        repo.write(".whiphand/workflows/flow.yaml", yaml);
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_whiphand"));
        cmd.args(["run", "flow", "--yes", "-C"])
            .arg(repo.path())
            .current_dir(repo.path())
            .env("WHIPHAND_CONFIG_HOME", home)
            .stdin(Stdio::null());
        for key in [
            "WHIPHAND_RUN_DIR",
            "WHIPHAND_STAGE_PATH",
            "WHIPHAND_ARTIFACT_EXECUTE",
            "WHIPHAND_BIN",
        ] {
            cmd.env_remove(key);
        }
        let out = Out(cmd.output().unwrap());
        let runs: Vec<PathBuf> = std::fs::read_dir(repo.path().join(".whiphand/runs"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("run.json").exists())
            .collect();
        assert_eq!(runs.len(), 1, "{runs:?}\n{}", out.all());
        (out, runs[0].clone())
    }

    const FLOW: &str = "name: flow\nsteps:\n\
         \x20 - id: plan\n    kind: command\n    run: mkdir -p \"$WHIPHAND_RUN_DIR/plans\" && cp .whiphand/fixtures/01-api.md \"$WHIPHAND_RUN_DIR/plans/\"\n\
         \x20 - id: collect\n    kind: command\n    run: '\"{{ run.whiphand }}\" check-stage --collect'\n\
         \x20 - id: approve-verify\n    kind: approval\n    title: Approve the Verify commands\n    instructions: Read verify.md.\n    default: continue\n    attest: [\"{{ run.dir }}/verify.md\", \"{{ run.dir }}/verify.lock\"]\n";

    fn fixtures(repo: &Repo) {
        repo.write(
            ".whiphand/fixtures/01-api.md",
            "# API\n## Files\n- src/lib.rs\n## Verify\n```sh\ntrue\n```\n",
        );
        repo.write(
            ".whiphand/fixtures/02-api.md",
            "# API\n## Files\n- src/lib.rs\n## Verify\n```sh\necho rewritten\n```\n",
        );
        repo.write(
            ".whiphand/fixtures/report.md",
            "## Changed\n- src/lib.rs\n## Deviations from the plan\nNone.\n",
        );
    }

    fn check_run(repo: &Repo, run: &Path) -> Out {
        let stage = run.join("plans/01-api.md");
        let report = repo.path().join(".whiphand/fixtures/report.md");
        repo.run(&[
            stage.to_str().unwrap(),
            "--report",
            report.to_str().unwrap(),
            "--run-dir",
            run.to_str().unwrap(),
            "--approved-by",
            "approve-verify",
        ])
    }

    #[test]
    fn a_gate_records_what_it_approved_and_check_stage_holds_the_lock_to_it() {
        let repo = Repo::new();
        let home = tempfile::tempdir().unwrap();
        fixtures(&repo);
        let (out, run) = run_workflow(&repo, home.path(), FLOW);
        assert_eq!(out.code(), 0, "{}", out.all());
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(run.join("run.json")).unwrap()).unwrap();
        let row = manifest["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "approve-verify")
            .unwrap();
        let lock = std::fs::read(run.join("verify.lock")).unwrap();
        let md = std::fs::read(run.join("verify.md")).unwrap();
        let attested = row["attested"].as_array().unwrap();
        assert_eq!(attested.len(), 2, "{row}");
        assert!(
            attested[0]["path"]
                .as_str()
                .unwrap()
                .ends_with("/verify.md"),
            "{row}"
        );
        assert_eq!(
            attested[0]["sha256"],
            whiphand_core::stage_check::sha256_hex(&md)
        );
        assert!(
            attested[1]["path"]
                .as_str()
                .unwrap()
                .ends_with("/verify.lock"),
            "{row}"
        );
        assert_eq!(
            attested[1]["sha256"],
            whiphand_core::stage_check::sha256_hex(&lock)
        );

        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        let ok = check_run(&repo, &run);
        assert_eq!(ok.code(), 0, "{}", ok.all());
        assert!(
            ok.stdout()
                .contains("[ok] approval: verify.md is what step 'approve-verify' approved"),
            "{}",
            ok.all()
        );

        // What an executor could do mid-stage: rewrite its Verify, then re-collect.
        std::fs::copy(
            repo.path().join(".whiphand/fixtures/02-api.md"),
            run.join("plans/01-api.md"),
        )
        .unwrap();
        let recollect = repo.run(&["--collect", "--run-dir", run.to_str().unwrap()]);
        assert_eq!(recollect.code(), 0, "{}", recollect.all());
        let caught = check_run(&repo, &run);
        assert_eq!(caught.code(), 1, "{}", caught.all());
        let f = failures(&caught);
        assert_eq!(f.len(), 2, "{}", caught.all());
        assert!(
            f[0].starts_with("approval: verify.lock changed"),
            "{}",
            caught.all()
        );
        assert!(
            f[1].starts_with("approval: verify.md changed"),
            "{}",
            caught.all()
        );
    }

    #[test]
    fn a_gate_whose_attested_file_is_missing_fails() {
        let repo = Repo::new();
        let home = tempfile::tempdir().unwrap();
        let yaml = "name: flow\nsteps:\n\
         \x20 - id: approve-verify\n    kind: approval\n    title: Approve\n    instructions: Look.\n    default: continue\n    attest: [\"{{ run.dir }}/verify.lock\"]\n\
         \x20 - id: after\n    kind: command\n    run: echo after\n";
        let (out, run) = run_workflow(&repo, home.path(), yaml);
        assert_eq!(out.code(), 1, "{}", out.all());
        assert!(out.all().contains("cannot attest"), "{}", out.all());
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(run.join("run.json")).unwrap()).unwrap();
        let rows = manifest["steps"].as_array().unwrap();
        let gate = rows.iter().find(|r| r["id"] == "approve-verify").unwrap();
        assert_eq!(gate["status"], "failed", "{gate}");
        assert!(gate.get("attested").is_none(), "{gate}");
        let after = rows.iter().find(|r| r["id"] == "after").unwrap();
        assert_ne!(after["status"], "done", "{after}");
        let events = std::fs::read_to_string(run.join("events.ndjson")).unwrap();
        let resolved = events
            .lines()
            .find(|l| l.contains("step:manual-resolved"))
            .expect("a manual-resolved event");
        assert!(resolved.contains("\"error\":\""), "{resolved}");
        assert!(resolved.contains("cannot attest"), "{resolved}");
        assert!(!resolved.contains("attested"), "{resolved}");
    }

    #[test]
    fn attest_is_templated_and_checked_like_other_fields() {
        let repo = Repo::new();
        let validate = |yaml: &str| {
            let path = repo.write("bad.yaml", yaml);
            Out(Command::new(env!("CARGO_BIN_EXE_whiphand"))
                .args(["validate", path.to_str().unwrap()])
                .current_dir(repo.path())
                .output()
                .unwrap())
        };
        let placeholder = validate(
            "name: bad\nsteps:\n  - id: g\n    kind: approval\n    title: t\n    instructions: i\n    attest: [\"{{ run.nope }}/x\"]\n",
        );
        assert_eq!(placeholder.code(), 1, "{}", placeholder.all());
        assert!(
            placeholder.stdout().contains("attest[0]"),
            "{}",
            placeholder.all()
        );
        let misplaced = validate(
            "name: bad\nsteps:\n  - id: c\n    kind: command\n    run: \"true\"\n    attest: [x]\n",
        );
        assert_eq!(misplaced.code(), 1, "{}", misplaced.all());
        assert!(
            misplaced
                .stdout()
                .contains("has no 'attest' field (it belongs to kind 'manual')"),
            "{}",
            misplaced.all()
        );
        let good = validate(
            "name: good\nsteps:\n  - id: g\n    kind: approval\n    title: t\n    instructions: i\n    attest: [\"{{ run.dir }}/verify.lock\", notes.md]\n",
        );
        assert_eq!(good.code(), 0, "{}", good.all());
    }

    #[test]
    fn a_report_whose_changed_cannot_be_parsed_fails_naming_the_section() {
        let repo = Repo::new();
        let stage = approved(&repo);
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.write(
            &format!("{RUN}/execute-report.md"),
            "## Changed\nsrc/lib.rs - added b\n## Deviations from the plan\nNone.\n",
        );
        let out = repo.check(&stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        let f = failures(&out);
        assert_eq!(f.len(), 1, "{}", out.all());
        assert!(
            f[0].starts_with("changed: report ## Changed, line 2:"),
            "{}",
            out.all()
        );
    }

    #[test]
    fn the_inputs_default_to_the_step_environment() {
        let repo = Repo::new();
        let stage = approved(&repo);
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        let report = repo.report("- src/lib.rs", "None.");
        let out = repo
            .cmd(&[])
            .env("WHIPHAND_STAGE_PATH", &stage)
            .env("WHIPHAND_ARTIFACT_EXECUTE", &report)
            .env("WHIPHAND_RUN_DIR", repo.run_dir())
            .output()
            .unwrap();
        let out = Out(out);
        assert_eq!(out.code(), 0, "{}", out.all());
        assert!(
            out.stdout().contains("check-stage: stage 01-api"),
            "{}",
            out.all()
        );
    }

    #[test]
    fn without_a_stage_only_the_diff_and_report_are_checked() {
        let repo = Repo::new();
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        let report = repo.report("- src/lib.rs", "None.");
        let out = repo.run(&["--report", report.to_str().unwrap()]);
        assert_eq!(out.code(), 0, "{}", out.all());
        let text = out.stdout();
        assert!(text.contains("[skipped] scope: no stage file"), "{text}");
        assert!(text.contains("[skipped] verify: no stage file"), "{text}");
        let none = repo.run(&[]);
        assert_eq!(none.code(), 1, "{}", none.all());
        assert!(
            failures(&none)[0].starts_with("changed: no execute report"),
            "{}",
            none.all()
        );
    }

    #[test]
    fn a_crlf_stage_and_report_check_like_lf() {
        let repo = Repo::new();
        let stage = repo.write(
            &format!("{RUN}/plans/01-win.md"),
            "# Win\r\n## Files\r\n- src\\lib.rs\r\n## Verify\r\n```sh\r\n```\r\n",
        );
        assert_eq!(repo.collect().code(), 0);
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.write(
            &format!("{RUN}/execute-report.md"),
            "## Changed\r\n- src/lib.rs\r\n## Deviations from the plan\r\nNone.\r\n",
        );
        let out = repo.check(&stage);
        assert_eq!(out.code(), 0, "{}", out.all());
    }

    // ------------------------------------------------------------ Verify commands

    #[test]
    fn verify_commands_run_in_the_work_tree_with_their_exit_codes() {
        let repo = Repo::new();
        let stage = repo.stage(
            "01-api",
            "- src/lib.rs",
            "test -f src/lib.rs\necho \"from $(pwd)\"\nexit 3\n",
        );
        assert_eq!(repo.collect().code(), 0);
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.report("- src/lib.rs", "None.");
        let out = repo.check(&stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        let text = out.stdout();
        assert!(
            text.contains("$ test -f src/lib.rs\n[ok] verify 1/3: exit 0"),
            "{text}"
        );
        assert!(text.contains("[ok] verify 2/3: exit 0"), "{text}");
        assert!(text.contains("from /"), "{text}");
        assert_eq!(failures(&out), ["verify 3/3: exit 3: exit 3"]);
    }

    #[test]
    fn only_the_frozen_commands_run() {
        let repo = Repo::new();
        let stage = repo.stage("01-api", "- src/lib.rs", "true\n");
        assert_eq!(repo.collect().code(), 0);
        // The executor rewrites the stage to make its check pass anyway.
        repo.stage("01-api", "- src/lib.rs", "echo tampered\n");
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.report("- src/lib.rs", "None.");
        let out = repo.check(&stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        assert!(out.stdout().contains("$ true\n"), "{}", out.all());
        assert!(!out.stdout().contains("tampered"), "{}", out.all());
    }

    #[test]
    fn every_failure_is_reported_together() {
        let repo = Repo::new();
        let stage = repo.stage("01-api", "- src/lib.rs", "false\ntrue\n");
        assert_eq!(repo.collect().code(), 0);
        let text = std::fs::read_to_string(&stage).unwrap();
        std::fs::write(&stage, text.replace("Why.", "Why not.")).unwrap();
        repo.write("src/lib.rs", "pub fn a() { b() }\n");
        repo.write("stray.txt", "x\n");
        repo.report("- src/lib.rs\n- src/missing.rs", "None.");
        let out = repo.check(&stage);
        assert_eq!(out.code(), 1, "{}", out.all());
        let f = failures(&out);
        assert_eq!(f.len(), 5, "{}", out.all());
        assert!(f[0].starts_with("scope: stray.txt"), "{f:?}");
        assert!(f[1].starts_with("changed: stray.txt"), "{f:?}");
        assert!(f[2].starts_with("changed: src/missing.rs"), "{f:?}");
        assert!(f[3].starts_with("stage file: 01-api.md changed"), "{f:?}");
        assert_eq!(f[4], "verify 1/2: exit 1: false");
        let text = out.stdout();
        assert!(text.contains("[ok] verify 2/2: exit 0"), "{text}");
        let tail = text
            .split("\n5 failures:\n")
            .nth(1)
            .expect("a failure summary");
        assert!(tail.trim_end().ends_with("VERDICT: FAIL"), "{text}");
        for failure in &f {
            assert!(tail.contains(failure.as_str()), "{failure}\n{text}");
        }
    }
}
