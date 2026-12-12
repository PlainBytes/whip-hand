# Human steps

`manual` and `approval` steps stop the run and ask you. They are how a workflow gets your
sign-off on a diff, your approval of commands before they run unattended, or a note that later
steps read. The two kinds work the same; `approval` is the clearer name for a gate.

```yaml
- id: sign-off
  kind: approval
  verdict: true
  title: "Ship {{ inputs.feature }}?"
  instructions: Approve, or request changes with comments on the whole change or on single files.
  show_diff: true
  capture: review
  inputs: [review]
  output: feedback.md
```

| Field | What it does |
|---|---|
| `title`, `instructions` | What the question says. Placeholders work here. |
| `show_diff` | Show the working tree's changes against `HEAD`. |
| `inputs` | Artifacts to show beside the question, such as a review or a plan. |
| `capture` | `note` asks for free text; `review` takes comments on the change and on single files (below). |
| `default` | The answer `--yes` takes: `continue`, `abort`, or `ask` to always wait for a person. |
| `attest` | Files whose content your approval stands for (below). |
| `verdict` | Make the answer a pass (*continue*) or fail (*retry*), for a loop's `until`. |
| `output` | Where your answer and comments are written, for later steps to read. |

## Where you answer

- **On a terminal**, `whiphand run` asks on the terminal. It lists the step's inputs by path,
  and prints any input that is a command log (`.log`, up to 32 KB) in full, so commands you are
  approving are on screen.
- **In the desktop app**, the question takes the whole run page: the changes file by file, side
  by side, and each input in full, with the choices along the bottom. You can back out to the
  run page and return; your typed comments are kept.
- **In the terminal UI**, `m` opens the waiting step: instructions, artifacts, the run's diff, a
  note and per-file comments.

Without a terminal, `whiphand run` fails at the step, naming it, unless you pass `--yes`, which
takes the step's `default` and says so. The desktop's "Approve gates automatically" switch does
the same.

**`default: ask`** is never answered by `--yes` or by the desktop's switch: the run waits for a
person, and without a terminal it fails there, resumable. Use it for a gate whose approval lets
something run unattended later, like the starter workflows' Verify gate.

`show_diff` shows the working tree against `HEAD`, so tell the implementing agent to leave its
work uncommitted. An agent that commits as it goes leaves you approving an empty diff, so an
agent step that moves `HEAD` fails unless it sets `allow_commits: true`. The starter workflows'
prompts say this.

## Sending work back

With `capture: review` inside a loop, a gate offers **Request changes**: you leave an overall
comment, a comment on any file in the diff, or both, and the loop goes round again with your
comments. Put the gate's id in the loop's `until:`, and name it in the `inputs` of the steps that
should read your feedback:

```yaml
- id: human-review
  kind: loop
  until: sign-off
  max_iterations: 5
  steps:
    - id: fix-cycle
      kind: loop
      until: review
      steps:
        - id: check-fix         # repeats until the checks pass, before review runs
          kind: loop
          until: checks
          steps:
            - id: execute
              inputs: [plan, checks, review, sign-off]  # sign-off: the previous round's feedback
              # ...
            - id: checks
              kind: command
              verdict: true
              output: checks.log
              # ...
        - id: review
          verdict: true
          inputs: [plan, execute, checks, sign-off]  # FAIL unless every request was addressed
          # ...
    - id: sign-off
      kind: approval
      verdict: true
      capture: review
      show_diff: true
      inputs: [review]
      output: feedback.md
```

This is the shape of `iterate`, and, without the checks loop, of `research`. `execute` sits inside
three loops, so it reads three forward references: `checks` from its own loop, `review` from one
loop out, and `sign-off` from two loops out. Each is dropped while its own loop is on its first
iteration.

Requesting changes sends `fix-cycle` round again with your feedback attached to both `execute`
and `review`. Because `review` reads it too, an attempt that ignored your request fails the
review, not just your next sign-off. Only the newest round's feedback is passed on, but every
round's stays in the run folder. The outer loop can run out of rounds like any loop; a resume
grants one more.

`whiphand validate` warns about a `capture: review` gate outside a loop, where you can't request
changes, and about one without `show_diff`, where there are no files to comment on. Both still
run.

Your answer is written to the step's `output` as markdown: whether you approved or requested
changes, the overall comment, and one section per commented file.

## Recording what was approved

`attest:` lists files, as templated paths, whose content your approval stands for. When you
answer *continue*, Whiphand records each file's SHA-256 in the run's state, which steps can't
rewrite. A later check, such as `whiphand check-stage --approved-by <gate>`, then compares the file
as it is with what you approved. A file that can't be read when you answer fails the step,
because an approval of nothing must not count as an approval of something.

See [Stages](stages.md#approving-the-verify-commands) for how the starter workflows use this.

## Next

- [Writing workflows](writing-workflows.md): loops, verdicts and inputs.
- [Starter workflows](starter-workflows.md): where these gates are used.
