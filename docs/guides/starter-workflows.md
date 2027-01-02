# Starter workflows

`whiphand init` gives you five workflows. Use them as they are, or copy one and change it. Three
build something and end with a human gate that can send the work back with comments for another
round, not only ship it or stop it.

| Workflow | Use it for | Branch | Ends with |
|---|---|---|---|
| `iterate` | a small change on the branch you are on | yours | a commit |
| `develop` | a larger feature, built in stages | `feature/<run slug>`, in its own worktree | a pushed branch |
| `factory` | a larger feature, taken to a pull request | as `develop` | a pull request with green CI |
| `research` | a question about the code or a topic | none | a report with sources |
| `author-workflow` | a new or changed workflow | none | a saved workflow file |

`iterate`, `develop` and `factory` keep headless steps lean: those steps load no plugins or MCP
servers, and get only the tools and effort their role needs, with their inputs, the diff and the
checks log already in the prompt. Their interactive planning step keeps your usual setup.
`research` gives its steps your full setup, so they can use any web tools you have.

To pick up a starter workflow added in a later version, or to undo your edits to one, run
`whiphand restore-workflows` (see the [CLI reference](../reference/cli.md#restore-workflows)).

## Actors

The starter workflows name no model. Each agent step names an
[actor](../reference/configuration.md#actors), a configured choice of harness, model and effort:

| Workflow | `planner` | `executor` | `reviewer` | `summarizer` |
|---|---|---|---|---|
| `iterate` | `plan` | `execute` | `review` | `commit-message` |
| `develop` | `plan` | `execute` | `review` | |
| `factory` | `plan` | `execute`, `ci-fix` | `review` | `issue-body`, `pr-summary` |
| `research` | `frame`, `research` | | `check` | |
| `author-workflow` | `design` | | | |

Out of the box all four run `claude`: the planner on `opus`, the executor on `sonnet` at medium
effort, the reviewer on `opus` at high effort and the summarizer on `haiku` at low effort.

### Switch an actor everywhere

Change the actor, not the workflows: every step that names it follows, from the next run. A
resumed run keeps what it started with.

From the CLI, `--global` changes it for every workspace, and without it only for this one:

```sh
whiphand config set actors.reviewer.runner copilot --global
whiphand config set actors.reviewer.model <model> --global
```

Setting another harness clears the actor's model and effort, so set the runner first.
`whiphand config unset actors.reviewer --global` takes the change back.

In the desktop app, the **Actors** section of **Preferences** changes the global actors, and the
same section on a workspace's **Settings** page overrides them for that workspace (press
**Save** there).

A workspace that overrides an actor keeps its own when you change the global one.

### Bring existing copies along

`init` copies the starter workflows, and a copy from an earlier release still names `claude` and
its models on each step, so changing an actor does nothing to it. Do one of these:

- `whiphand restore-workflows --replace` resets the starter workflows in the project scope to
  the current ones. It **overwrites your local edits**. Name workflows to replace only those, and
  add `--workspace` or `--global` for copies in those scopes. `--list` shows which copies are
  `modified` first, though a copy from an earlier release shows as `modified` even unedited.
- To keep your edits, replace `runner:`, `model:` and `effort:` on each agent step with the
  `actor:` from the table above.

Two steps differ from earlier releases with the built-in actors: `factory`'s `issue-body` and
`pr-summary` run on `haiku` instead of `sonnet`, and `research`'s `check` now runs at high effort.

## iterate

```sh
whiphand run iterate --input feature="add a health endpoint" --input test_command="cargo test"
```

`iterate` works on the branch you are on, in your own checkout. It never switches or creates a
branch, so run it again for the next small step on the same branch.

1. **Plan** with you, once, in a live session (the `planner` actor). End it with `/exit` when you
   agree.
2. **Implement and check** in a loop: a headless executor makes the change, then a `checks`
   command runs `whiphand check-stage` (the diff isn't empty, and the executor's report lists
   exactly the changed files), your `test_command` and your optional `lint_command`. Any failure
   goes straight back to the executor.
3. **Review**: once the checks pass, an independent headless reviewer reads the plan, the
   report, the checks log and the diff, and passes or fails the change. A failure goes back to
   the executor.
4. **Sign off**: you see the diff and the review. Approve, or request changes with comments on
   the whole change or on single files, which start another round.
5. **Commit** the signed-off work with a message a model writes from the diff.

Anything already uncommitted when it starts ends up in its commit. A first step records it, so the
review doesn't count it against the run.

| Input | Default | |
|---|---|---|
| `feature` | required | What to change. |
| `test_command` | `npm test` | Blank skips tests. |
| `lint_command` | blank | Blank skips linting. |

## develop

`develop` is for a larger feature. It runs on `feature/<run slug>` in its own git worktree,
brought up to your trunk's remote state, so your checkout is never touched and two runs can't
collide. See [Worktrees and workspaces](worktrees.md).

1. **Plan** with you in a live session. The planner cuts the plan into stage files, each with its
   `## Files` and the `## Verify` commands that prove it.
2. **Approve the Verify commands.** Before any stage is built, you see every stage's Verify
   commands at a gate that `--yes` never answers, because they run unattended later. Request
   changes to send the planner back.
3. **Build each stage** in turn: implement, check, review, as in `iterate`. Each stage's
   `checks` also runs exactly the approved Verify commands, and fails a change outside the
   stage's `## Files` that the executor doesn't explain.
4. **Accept each stage** at a gate, then commit it. The commit message is the stage's title and
   `## Goal`, written by a command, not a model.
5. **Push** the branch. Leave the push command blank to skip it.

The stage gate defaults to `continue`, so `whiphand run develop --yes` (or the desktop's
"Approve gates automatically") accepts every stage without asking once the Verify commands are
approved. See [Stages](stages.md) for how stages work.

| Input | Default | |
|---|---|---|
| `feature` | required | What to build. |
| `base` | `main` | The branch to start from. |
| `test_command` | blank | Blank skips tests. |
| `lint_command` | blank | Blank skips linting. |
| `push_command` | `git push -u origin HEAD` | Blank skips pushing. |

## factory

`factory` is `develop` taken all the way to a pull request, and is GitHub only. It needs the `gh`
CLI, logged in, and an `origin` remote on GitHub.

After the same planning and Verify gate, it:

1. Opens one GitHub issue for the run, or links the one its `issue` input names. An agent writes
   the body from the plan, using the repository's issue template.
2. Builds the stages, each commit referring to that issue. It stops the run at a stage whose AI
   review never passed, instead of accepting it.
3. Pushes, and opens the pull request, or updates the branch's open one. An agent writes the
   description from the plan, using the repository's pull request template.
4. Waits for CI. A failed or cancelled check's log goes to a fixing agent, for up to four rounds.

A pull request that reports no checks fails the wait, so the run stops for you. Set the
`allow_no_checks` input to `yes` for a repository without CI. `allow_no_checks` never lets the
wait pass when the branch changed `.github/workflows`, and a fix that edits `.github` stops the
run for you.

| Input | Default | |
|---|---|---|
| `feature` | required | What to build. The plan sets the issue and pull request title. |
| `base` | `main` | The branch to start from and to open the pull request against. |
| `issue` | blank | An existing issue number to link, instead of opening one. |
| `test_command`, `lint_command` | blank | As in `develop`. |
| `ci_timeout_minutes` | `60` | How long to wait for CI on each round. |
| `allow_no_checks` | `no` | `yes` passes CI when the pull request reports no checks. |

Its stage gate defaults to `continue`, so `whiphand run factory --yes` runs unattended from the
Verify gate to a green pull request.

## research

`research` builds nothing. You settle the question with the agent in a live chat: what to read
first, what is in and out of scope, which sources count, and what the answer must contain. Then:

1. A headless agent investigates and writes `report.md`: an answer, evidence with a `file:line`
   or a URL for every claim, confidence and gaps, and open questions.
2. A second agent checks it against your question and spot-checks its sources, and sends it back
   if a claim has no source or a source doesn't say what the report claims.
3. You read the report. Accept it, or send it round again with a comment.

## author-workflow

`author-workflow` builds a workflow, not code.

```sh
whiphand run author-workflow --input goal="plan, build, review" --input name=pbr
```

Give it a `goal`, the `name` to save it as, and optionally a `scope` (`project`, the default,
`workspace` or `global`).

1. An interactive session reads `whiphand workflow-reference` and works out the steps, runners,
   loops, gates and inputs with you, one question at a time. It keeps the draft in the run folder
   and validates it before it ends.
2. A `check` step runs `whiphand validate` on the draft and prints it. A draft with problems goes
   back to the session with the log attached.
3. You read the YAML at the sign-off. Approve it, or request changes and the session reopens
   with your comments.
4. Once approved, `save` writes it with `whiphand new-workflow <name> --from <draft> --replace`.

To change an existing workflow, attach it:

```sh
whiphand run author-workflow --attach .whiphand/workflows/x.yaml --input goal="add a test gate" --input name=x
```

Nothing in the repository changes until `save`.

In the desktop app, the Workflows page's **Design with AI** starts this workflow with its inputs
to fill in, and **Edit with AI**, in a workflow's editor, attaches that workflow and leaves only
the goal. Once `save` has succeeded, the run's page offers **Open in editor**.

## Next

- [Writing workflows](writing-workflows.md): how to change these or write your own.
- [Stages](stages.md): how `develop` and `factory` build a feature in stages.
- [Human steps](human-steps.md): gates, sign-offs and sending work back.
