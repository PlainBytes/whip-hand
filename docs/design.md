# Design: `whiphand` — a workflow runner for LLM CLIs

## Background

The requirement (2026-09-01): drive different LLM CLIs per workflow step — e.g. plan with
one model, execute with another, review with a third — in one working folder. Neither
`claude` nor `copilot` can drive another vendor's CLI as a subprocess, only models within
their own harness, so that gap needed something external to both. Comanda (Go) was rejected
for having no Copilot CLI provider; Archon (TypeScript) came closest — provider registry,
per-node tool/model policy, a git-mutation assertion for read-only nodes — but its
multi-turn chat is web-UI-only and its stack (Docker Compose, Postgres, a separate
auth-service) is far heavier than the problem warrants. `whiphand` borrows proven ideas from
Archon's schema rather than reinventing them: per-step tool allow/deny lists, a git
working-tree mutation assertion for read-only steps, and typed output artifacts addressable
by role (`plan`, `findings`, `report`) rather than by guessing a filename.

## Summary

`whiphand` executes **workflows**: an ordered list of steps against a working folder, each step
pinned to its own runner (`claude`, `copilot`, …), model, and tool policy. The canonical
workflow is *plan* interactively with Opus → *execute* headlessly with Copilot/GPT →
*review* headlessly with Haiku.

Decisions carried in from research and from direct discussion:

1. Node + TypeScript.
2. Plan-type steps are a **live interactive chat** in the terminal; execute/review steps
   run headless.
3. Plan and review steps are read-only; only execute steps may modify the working tree.
4. What happens after a review finds problems is **configurable per workspace**, not fixed
   by the tool.
5. A future frontend is planned as **Tauri**, not a web server or Electron app. This shapes
   the architecture from the start (see "The TTY seam" below) rather than being retrofitted.

## Why the two target CLIs make a thin adapter layer viable

All flags below were confirmed directly against `claude --help` and `copilot --help` at
the time this table was written — not taken from memory or documentation that could be
stale. Re-check against a current install before relying on an exact flag spelling; `whiphand
doctor` reports the installed versions.

| Capability | `claude` | `copilot` | `opencode` |
|---|---|---|---|
| Interactive session, seeded with a prompt | `claude "<prompt>"` | `copilot` (interactive by default; a prompt can auto-execute) | `opencode --prompt "<p>"` (auto-submits on the home screen, 2.0.19+) |
| Headless / non-interactive | `-p`, `--print` | `-p`, `--prompt <text>` | `run [message..]` |
| Model selection | `--model <alias\|full-id>` (e.g. `opus`, `claude-opus-5`) | `--model <id>` | `-m provider/model` |
| Pin a specific session id | `--session-id <uuid>` (must be a valid UUID) | `--session-id <id>` (1.0.83+: mints, same as claude) | — (cannot be minted; see below) |
| Resume a session | `-r, --resume [id]` | `-r, --resume[=id]` | `-s, --session <id>` |
| Continue most recent | `-c, --continue` | `--continue` | `-c, --continue` |
| Deny specific tools | `--disallowedTools <tools...>` | `--deny-tool[=tools...]` | `permission` config, per pattern (`allow`/`ask`/`deny`) |
| Restrict to a tool allowlist | `--allowedTools <tools...>` | `--allow-tool[=tools...]`, `--available-tools[=tools...]` | `permission` config (same mechanism, no separate allowlist flag) |
| Built-in tools the model sees | `--tools <tools...>` (`""` none, `default`, or names) | `--available-tools[=tools...]` (exact tool names; hides MCP tools it does not name) | `permission` config: a tool denied on `*` |
| Reasoning effort | `--effort low\|medium\|high\|xhigh\|max` | `--reasoning-effort none\|minimal\|low\|medium\|high\|xhigh\|max` (`--effort` is an undocumented alias) | `--variant <v>` (`run` only; the TUI has none — set via the agent config's own `variant` field instead) |
| Extra working directories | `--add-dir <dirs...>` | `--add-dir <dir>`, `-C <dir>` | `permission.external_directory`, per pattern |
| Structured output | `--output-format text\|json\|stream-json` (NDJSON needs `--verbose`) | `--output-format json --stream on` (JSONL, one object per line) | `run --format json` (NDJSON) |
| Transcript export | — (use resume harvest, below) | — (use resume harvest, below) | `opencode export <id>` (not used by whiphand) |

The two original CLIs are close to isomorphic on exactly the primitives a workflow runner
needs: model selection, session identity, resumability, and tool policy. That symmetry is
what made a thin, uniform adapter interface viable instead of one bespoke integration per
CLI. opencode breaks the "session identity" isomorphism — it cannot be handed an id, only
asked afterwards what id it picked — which is why the adapter interface has a second
capability for minting (`sessionIdCapture`, alongside `sessionIdInjection`; see "Adapter
interface" below) rather than assuming every runner can be pinned up front.

## Architecture

Three layers, split specifically so the Tauri app reuses everything except
terminal rendering:

```
crates/whiphand-core
                  workflow schema + validation, run engine, adapter registry,
                  artifact store, JSON event stream. No terminal I/O, and it
                  never itself spawns an interactive step.
crates/whiphand-cli
                  the `whiphand` binary. Renders core's events to the terminal,
                  and is the thing that owns the TTY for interactive steps.
apps/desktop      Tauri. Runs the agent (crates/whiphand-agent: the JSON-RPC
                  surface over core) in-process, consumes the same event stream
                  as the CLI, and attaches the operator to interactive steps
                  via its own PTY widget instead of inherited stdio.
```

The engine was first written in TypeScript and ported to Rust (docs/migration.md).
Module names in this document that end in `.ts` name the TS original; each Rust
module's header names the TS file it ports.

### The TTY seam

This is the one decision made specifically because a Tauri frontend is planned, not
because the CLI needs it today. A Tauri webview cannot inherit the CLI process's stdio the
way a child process can — it needs to own its own pseudo-terminal. If `core` spawned
interactive processes directly with `stdio: 'inherit'`, every future frontend would be
stuck re-implementing or fighting that assumption.

So `core` never spawns an interactive step itself. It resolves the step into a
`SpawnSpec` (built by `crates/whiphand-core/src/adapters/` — argv/cwd/env, an `interactive` flag, and the
optional `endSession`/`awaitState`/`capture`/`progress` extras the sections below explain)
and hands it to whichever frontend is running.

The **frontend** decides how to attach the human: the `whiphand` CLI spawns with
`stdio: 'inherit'`; a Tauri app spawns into its own PTY widget in the webview. `core`
resumes control only after the frontend reports the interactive process has exited, then
proceeds to harvest (below). Getting this seam right now costs nothing extra; deferring it
until the Tauri app exists would mean rewriting the run engine's control flow later.

### Frontends

Three front ends drive the same engine, and the TTY seam above is what lets
each attach the human its own way:

- the **CLI** (`crates/whiphand-cli`) spawns an interactive step with the
  terminal inherited, so the harness has the user's terminal to itself;
- the **desktop app** (`apps/desktop`) runs the agent's `Host` in-process; the
  agent spawns the step in a PTY it owns and the webview shows it in xterm.js;
- the **TUI** (`whiphand tui`, `crates/whiphand-tui`, docs/tui-plan.md) is one
  more in-process client of a `Host`. It attaches to the same agent-owned PTY
  by leaving its own screen and passing the PTY's bytes straight through to
  the real terminal, and the user's keys back, until a detach key.

The CLI and the TUI are one executable, `whiphand`: `whiphand tui`, or bare
`whiphand` when both stdin and stdout are a terminal (from a script or a pipe,
bare `whiphand` stays the usage error). It ships on its own (a static Linux
binary, a Windows exe, a `whiphand-cli` .deb, winget) and inside the desktop
bundle as a sidecar. The desktop's own executable is `whiphand-desktop`, and
`whiphand desktop` starts it, so `whiphand` is the one name a user types.

The desktop and the TUI share the agent's jobs, PTYs and scrollback, and so
behave alike by construction; neither forks behaviour the other needs, which
lives in the shared crates instead. Feature parity between the two UIs is not
a goal. Desktop-only by design, so not a TUI bug:

- the file explorer and its pdf, mermaid and image viewers;
- remote access (the TUI's agent runs without it, so it never binds the
  desktop's port);
- the embedded terminal pane (the TUI attaches to a session full screen
  instead).

### Adapter interface

`RunnerAdapter` (`crates/whiphand-core/src/adapters/mod.rs`) is `id`, a `capabilities` map
(`sessionIdInjection`, `sessionIdCapture`, `sessionResume`, `toolDenial`, `shareTranscript`),
`detect()`, and three `Step → SpawnSpec` builders (`interactive`, `headless`, `harvest`),
plus two optional methods: `suggestName?` (run auto-naming) and `listModels?` (feeds the
workflow editor's Model field with suggestions and typo warnings). Both are optional, and
the absence of either *is* the capability check — a runner with no way to answer simply
gets no picker, or never auto-names a run, and the field stays free text with no warnings.

`sessionIdInjection` and `sessionIdCapture` are two ways to reach the same place — an
interactive step's harvest needs *some* id to resume — for runners that mint an id
differently. claude and copilot take `sessionIdInjection`: whiphand generates a UUID before
the step ever spawns and hands it over. opencode cannot be handed one, so it takes
`sessionIdCapture` instead: the runner reports whatever id it picked, read back by an
optional `captureSessionId?(step, ctx)` once the interactive spawn has exited 0, and folded
into the run the same way an injected id is (`step:session`, mirroring `step:spawn`'s own
role for `sessionStarted`). `registry.ts`'s interactive-mode gate accepts either capability
paired with `sessionResume`, or `shareTranscript` on its own — a runner needs one resumable
identity mechanism or a transcript, not necessarily both kinds of identity.

The registry is a plain map keyed by adapter `id`, so adding `codex` or `gemini` later is
additive, not a change to the engine. A step that requests a capability its adapter
doesn't have (e.g. `mode: interactive` on an adapter without `sessionResume`) must fail at
**workflow validation time**, before any process spawns — not discovered mid-run.

### Headless step progress

A headless step's stdout is a pure side-channel — the model writes its artifact through
its own Write tool, and the verdict is read back out of that *file* — so `headless()`
switches both runners to structured output and sets `SpawnSpec.progress.format`. Whoever
spawns the process (the CLI, or the desktop's agent) hands raw lines back through
`spawnHeadless`'s optional `onLine`; only `crates/whiphand-core/src/engine/progress.rs` parses
them, so neither frontend knows a runner's schema.

`parseProgressLine` is total: an unrecognized, malformed or empty line yields `null`.
These are third-party output schemas, far less stable than the flag table above, and a
runner changing its output must degrade what the UI shows rather than take a run down.
`parity/fixtures/progress/` holds a recorded run per runner, which is what turns that
drift into a failing test instead of a silently blank panel.

A `usage` report is that spawn's running total. claude's comes from its closing `result`
event: `turns` and `costUsd`, plus the token counts from its `usage` (`inputTokens`,
`cacheReadTokens`, `cacheWriteTokens` for `cache_creation_input_tokens`, `outputTokens`) and
the same per model from its `modelUsage`, under `modelUsage[<model>]` with `costUsd` beside
them. They fold into the step's manifest `progress` like the cost does, a stage's rollup and the
run total sum them, and a count that is missing, negative,
fractional or not a number is left out rather than failing anything. Copilot and opencode
report no tokens, and older runs have none, so those summaries read as they always did.
A claude `result` with `is_error` also hands its `result` text back as the failure reason.

A step can spend in more than one spawn: an interactive step's session (its usage read from
the runner's own record, see "The interactive handoff"), then its harvest. Each report is its
*spawn's* running total, so a later report of the same spawn replaces the one before it (a
headless claude step's one `result`, opencode's counts that grow turn by turn), while a new
spawn's reports *add* to what the step's earlier spawns spent: every counter, and
`modelUsage` per model and per field. `step:spawn` marks where one spawn ends and the next
begins, and `step:start` starts the sum over, so a retry, a resumed step or the next loop
iteration records its own spend. One exception comes from claude itself: a
harvest resumes the session, so its `modelUsage` and `costUsd` are the whole session's (see
"The interactive handoff"). A retry can land on the row an earlier attempt filled (same
id, iteration, loops and stage): the new execution's first `usage` report clears that row's
counters before it lays its own over them (its `lastAction` stays), so two attempts' figures
never mix, even when the retry's session fails and no harvest follows. The journal (`SpawnUsage` in `log_rows.rs`),
the desktop store (`reportUsage` in `shared/log-rows.ts`) and the CLI's summary line, now
printed for interactive agent steps too, fold the same way.

The normalized reports ride the `WhiphandEvent` stream as `step:progress`, so the CLI and the
desktop render from one source. `RunJournal` treats them as its one **ephemeral** event
class: their counters and last action fold into the in-memory manifest, but they are
neither appended to `events.ndjson` nor allowed to schedule a manifest write. A chatty
step would otherwise rewrite `run.json` hundreds of times and persist a whole transcript
as a side effect. `step:done` always follows, so a finished step's summary is durable.

In the desktop app these reports land on the **Terminal tab**, which is the single "what is
running right now" surface: the xterm while an interactive step holds a pty, and otherwise
the running headless step's feed. A dead session never outranks live work there — an
interactive step followed by headless ones is the ordinary workflow shape. The feed clears
at every `step:start`, so it only ever shows the step running now, and every line is
prefixed with the id of the step that wrote it. It is live-only: a run reopened or started
from `whiphand run` has no feed until the next line arrives, because the manifest keeps each
step's summary, not its transcript.

The tab carries **output only**. Which step is running, how long it has been going, what
phase it is in and what it has spent are facts *about* a step, so they live on that step's
pill in the stepper above — as does whether it is waiting on you. The rule is that no fact
on this screen is stated in two places: a status line over the feed repeated the pill's
clock and the feed's own last line, and read as a hang whenever the two disagreed. The rule
is per scope: a pill owns one step's facts, and a stage row owns the rollup over its stage
(step count, elapsed time, spend), and neither restates the other.

Spend reads the same on every surface: a cost to the cent (`$0.42`, `format_usd`) and, where
tokens are listed, a compact count (`950`, `12.3k`, `1.2M`, `format_tokens`), spelled once in
`format.rs` and copied in the desktop's `format.ts`; only `run.log` keeps the runner's
unrounded cost. The run as a whole is a third scope: its page head carries the run total
beside its elapsed time (`run_usage`/`run_spend` in `run_tree.rs`, `lib/spend.ts` in the
desktop), every row's spend added up, so every iteration of a loop counts, without turns,
which do not add up across sessions. Every figure sums every execution it covers: each loop
iteration is its own row holding only its own spend (`step:start` starts a row's usage over),
so a folded step's pill or tree line adds up its iterations (`leaf_usage`, `leafUsage`), a
stage's rollup adds up its steps' figures, and the run total is the sum of them all.

The strip, the stage line and the header show only the price, `$x.xx`, or nothing without a USD
cost (`spend_line`): a token total that adds cache reads to everything else reads as an alarming
number, since cache reads re-count the conversation context on every turn. The breakdown
(turns, the four token counts, premium requests, each model's cost and tokens, each step
execution's figures) lives only in the Costs tab (beside Log in the TUI, after Logs on the
desktop's run page), built by `cost_report` in `run_tree.rs` (`costReport` in `lib/spend.ts`); a figure nobody reported shows as `—`, never `0`, and a run without any spend
says so in one line. The CLI's summary line and `run.log` keep the full parts (`usage_parts`).
A step whose session usage could not be read shows the figure it has (its harvest's), and the
run's "Session usage unavailable" degradation says the figure is incomplete, in the run page's
Degraded bar and as a `run:degraded` row in the log.

## The interactive handoff

This is the part of the design that isn't just "call the CLI with different flags" — it's
the mechanism that makes a *live conversation* usable as a pipeline step.

**The problem:** a free-form interactive chat does not reliably produce a clean artifact
for the next step. Asking the operator to remember to paste or save the plan at the end is
not a design — it will be forgotten, and the workflow would silently pass an empty or stale
input to the execute step.

**The mechanism:** mint the session identity before the human ever sees it, hand over that
exact session for the live conversation, then harvest the outcome from the same session
headlessly, after the human has left:

1. `whiphand` generates a UUID for the step.
2. The frontend spawns the runner with a TTY attached and the session id pinned, with
   write tools already denied and the interactive guidance appended to the system prompt:
   ```
   claude --session-id <uuid> --model opus \
     --disallowedTools "Write Edit NotebookEdit" \
     --append-system-prompt "<interactive guidance>" \
     "<seeded prompt built from the workflow + prior step artifacts>"
   ```
3. The operator chats freely — refines the plan, asks questions, pushes back — and the
   session ends when they and the model agree the step's goal is met.
4. `whiphand` harvests, headless, with no human present, by resuming the *same* session:
   ```
   claude -p --resume <uuid> --model opus \
     "Write the plan we just agreed on to <output-path>. Output only the plan."
   ```
   The real claude harvest also passes `--output-format json`: the artifact arrives
   through the Write tool, so stdout is free to carry the one `result` event, which is
   parsed as `claude-json` progress and records its cost and tokens on the step. Its
   four token counts are the harvest's own turns, added to the session's (below); its
   `modelUsage` and `total_cost_usd` are totals for the whole resumed session, because
   claude restores the session's cost state on resume.
   Its `result` text (the reply, such as why it could not write the file) is logged as
   stdout, since a `json` run has no assistant events to show it otherwise, and a missing or
   empty artifact's failure quotes it, flattened to one line and cut at 300 characters, so
   every surface (the CLI, which echoes no structured stdout, included) shows why. Any
   stdout line that is not JSON is logged as it is, for every structured format; a blank
   one is skipped.
5. `whiphand` asserts the artifact file exists and is non-empty. If not, the step fails loudly —
   it does not silently pass an empty artifact downstream.

**The session's own spend.** An interactive session prints nothing whiphand parses, so
once it exits (and before the harvest spawns) core reads its usage from the runner's own
record of it (`engine/session_usage.rs`) and emits it as the main spawn's `usage` report;
the harvest's then adds to it. Before the session starts, whiphand notes how long those files
already are, so a session resumed from an earlier run counts only what this one added.

- **claude** writes `<config>/projects/<cwd>/<session id>.jsonl` (`$CLAUDE_CONFIG_DIR`, else
  `~/.claude`; the cwd with every character that is not an ASCII letter or digit, `/`, `.`,
  `\` and `:` included, turned into `-`; failing that folder, any project folder holding the
  id), and a subagent's turns to `<session id>/subagents/*.jsonl` beside it. Every assistant
  record's `message.usage` counts once per `message.id` (claude writes one message as several
  records), into `inputTokens`, `cacheReadTokens`, `cacheWriteTokens` and `outputTokens`.
  `<synthetic>` messages (an API error shown as a reply) and malformed lines are skipped.
  The read reports no `modelUsage` and no cost (a transcript has none, and no price is
  guessed): the step's `modelUsage` and `costUsd` are the harvest's alone, which already
  cover the whole session. When the session was resumed from an earlier run or loop
  iteration, those two include its spend as well (a known limit: nothing is subtracted),
  while the four token counts leave the earlier turns out.
- **copilot** (1.0.83 and later) writes `<home>/session-state/<session id>/events.jsonl`
  (`$COPILOT_HOME`, else `~/.copilot`), ending every clean exit with a `session.shutdown`
  whose `modelMetrics[<model>].tokenDetails` (`input`, `cache_read`, `cache_write`, `output`)
  and `totalPremiumRequests` are the session's totals across its resumes so far. The last one
  the session wrote, less the last one before it, is the session's usage, `premiumRequests`
  included.
- **opencode** is not read.

When the usage cannot be read (opencode, no home directory and no runner folder set, a
record that is missing, unreadable, not JSON lines, or for copilot has no summary with token
counts) the session records nothing, the step keeps whatever its harvest reports (nothing,
when the session failed and no harvest ran), and the run gets a `run:degraded` with capability `usage`
and the step's id. It never fails the step. Headless steps read nothing.

**The capture variant (opencode).** opencode cannot be handed a session id in step 2 — there
is no flag and no API call that mints one — so steps 1–2 invert: opencode spawns with no
identity pinned at all, picks one on its own the moment its session opens, and whiphand
learns it only *after* the human leaves, from the same await-state plugin that answers "is
the human needed" (see "Knowing when the session is waiting for the human" below). Step 4's
resume then targets that learned id (`-s <id>`) exactly as claude's `--resume` and
copilot's `--resume=` do. An id that never gets learned — the plugin didn't run, or ran and
still couldn't tell — fails the step outright rather than attempting a harvest with nothing
to resume; a fallback (`opencode session list`, matched to exactly one candidate) covers the
plugin not running at all, but ambiguity is never guessed through.

### Keeping the session in its lane, and getting it to end

Two things a seeded prompt alone does not achieve, both handled by the guidance appended
in step 2 (`engine/interactive-guidance.ts`, one shared text; claude takes it via
`--append-system-prompt`, copilot — which has no system-prompt flag — as a prompt prefix):

- **Scope.** Without it a runner reads the step prompt as an autonomous task and starts
  doing the *next* steps' work. The guidance branches on the step's `writes` flag: a
  read-only step is told to change nothing at all, including via the shell (tool denial
  alone doesn't cover `bash`); a writing step is told to propose and wait for a go-ahead.
  The run directory is explicitly carved out of that rule — harvest resumes this same
  session and asks it to write the artifact there.
- **Ending.** A runner in interactive mode is a REPL: it never exits on its own, so
  without a signal the operator has to quit it by hand, and a Ctrl-C exit code then fails
  the step. Instead the guidance tells the model to `touch` a marker
  (`<runDir>/.<stepId>.done`, `engine/session-end.ts`) once the human agrees the goal is
  met. The marker path rides on the `SpawnSpec`, so the path the model is told to create
  and the path the frontend watches are the same expression. A frontend that can watch the
  filesystem closes the session politely on sight — quit sequence, then SIGTERM, then
  SIGKILL — and reports exit 0, since the kill was on our own say-so. The desktop's
  **End session** button drives the identical path; the CLI, whose child owns the real
  TTY, still relies on the operator typing `/exit`.

In the desktop terminal, **Shift+Enter** and **Alt+Enter** insert a newline in the runner's
prompt and **Enter** submits. Both combos send the same bytes, ESC CR (`\x1b\r`) — xterm
already sends that for Alt+Enter, and `TerminalPanel` remaps Shift+Enter to it, since xterm
otherwise sends a bare CR that the runner cannot tell from Enter. One sequence serves every
runner; there are no per-adapter overrides.

### Knowing when the session is waiting for the human

A PTY existing does not mean anyone is waiting. Two channels answer that, and a
frontend that can watch the filesystem combines them (`agent/frontend.ts`):

- **The runner's own hooks (precise).** claude's inline `--settings` — the same
  object that already carries the marker's permission rule — installs four hooks
  that write `<runDir>/.<stepId>.await` (`engine/await-state.ts`): `Stop` →
  *your turn*, `PermissionRequest` → *needs permission*, `UserPromptSubmit`
  removes the file, and `Notification` dumps its raw payload, from which the
  agent maps `notification_type` (`idle_prompt` → *waiting for you*, claude's own
  judgement that the human has been silent about a minute; `elicitation_dialog`,
  a question put to the human, → *your turn*). Inline settings
  **merge** with the user's own, so their hooks still run alongside these.
  Every hook command ends `; exit 0` — a `Stop` hook exiting nonzero blocks the
  agent from stopping, and a `PermissionRequest` one exiting 2 denies the tool.
- **copilot's hooks, from a plugin mounted for the one session.** copilot reads
  hooks from plugins, and `--plugin-dir=<runDir>/.copilot-plugin-<stepId>` mounts
  one for this launch only (core writes its `.plugin/plugin.json` and
  `hooks/hooks.json` as spawn files). They write the same `.await` file:
  `agentStop` → *your turn*; `notification` dumps its payload, which carries
  claude's `notification_type` (`permission_prompt` when a tool waits for
  approval, `elicitation_dialog` when the agent asks a question through its
  `ask_user` tool); `userPromptSubmitted` and `postToolUse` remove the file,
  since either means the human answered. `permissionRequest` is deliberately
  not used: it also fires for a tool a flag already approves (the marker's
  `touch`), which would report a prompt nobody sees. Each entry has a `bash`
  command for POSIX and a `powershell` one for Windows, and each swallows its
  own failure and exits 0. The user's own hooks keep running alongside.
- **The terminal bell (runner-agnostic).** A standalone BEL in the PTY stream
  means *wants attention*. It is the fallback for a runner whose hooks did not
  run (copilot only rings it with `"beep": true`, off by default). BEL is also
  the terminator of an OSC sequence, and claude emits OSC title and hyperlink
  sequences constantly, so `agent/bel.ts` tracks OSC state and counts only bells
  that stand alone.
- **opencode's plugin (precise, and doing double duty).** opencode has no hooks, but it does
  have an in-process plugin API — a small generated `.mjs` module, delivered via
  `OPENCODE_CONFIG_CONTENT`'s `plugins: ["<dir>"]` and written to disk by core before the
  spawn (`SpawnSpec.files`, since adapters themselves never touch the filesystem). It
  subscribes to opencode's own event stream and writes the same `.await` file claude's hooks
  write, using the same JSON body `parseAwaitState` already reads — no agent-side change
  needed for a third runner to report through this channel. On the *root* session,
  `session.execution.succeeded`/`failed`/`interrupted` → `turn`; `permission.asked` and
  `form.created` (a question it asked) → `permission`; `session.execution.started`,
  `permission.replied`, `form.replied` and `form.cancelled` clear it. These are OpenCode 2.0's
  events: 1.x's `session.status`, `session.idle` and `question.*` never reach a 2.0 plugin.
  This is also the channel that solves session-identity capture (see "The capture variant"
  above): the same plugin writes the session id to a second file the instant the root
  session is created, since a plugin has direct filesystem access no tool permission gates.
  Subagent sessions (`session.created` with a `parentID`) are never adopted as the root —
  their own status chatter must never flap the root session's await-state. 2.0.18 does not
  show plugins `session.created` at all, so the first `session.execution.started`, which is
  always the root's, adopts the id there. Every handler is
  wrapped in its own try/catch: a plugin fault must degrade to "no await-state reported",
  never take the human's live session down with it.

Hooks and the plugin both win over the bell: a bell must never downgrade a state we
actually know. The model is never told the await file (or, for opencode, the session-id
file) exists — both are populated out-of-band.

All three CLIs support a headless print mode and some way to resume a specific session, so
this mechanism is uniform across `claude`, `copilot` and `opencode`, modulo the mint-vs-capture
split above. copilot's own `--session-id` used to only resume; as of 1.0.83 it mints a new
session exactly like claude's flag of the same name ("or set the UUID for a new session"),
so copilot moved onto the identical injection+resume path claude already used — it no
longer needs `--share`'s transcript export as a fallback capture mechanism, and that flag
is not used anywhere in this codebase any more.

## Read-only enforcement

A `writes: false` step (plan, review) gets two independent layers, because a prompt asking
the model not to edit files is a request, not a control:

1. **CLI-native tool denial, with the artifact let through.** Every runner denies file edits
   except to the step's own artifact, which the step must still be able to write with its
   file-writing tool. A shell heredoc is no substitute: a user's hook or policy may block the
   shell (one Windows run lost its review that way). claude headless gets
   `--disallowedTools=NotebookEdit` plus a `--settings` file allowing only
   `Write(//<artifact>)` and `Edit(//<artifact>)`. A deny rule beats every allow rule, so Write
   and Edit can't be denied outright. Claude matches Windows paths in POSIX form, so the rule
   spells `D:\x` as `//d/x`. Interactive claude keeps `--disallowedTools "Write Edit
   NotebookEdit"`, because its artifact comes from the harvest spawn. Copilot uses
   `--deny-tool=write` interactively, and headlessly an allowlist of `shell`, `url` and
   `write(<artifact>)`. Opencode's agent config denies `edit` on `*` and then allows the run
   directory: as a cwd-relative pattern when the run directory is inside the tree, and as an
   absolute one when it is outside (a worktree run). Tested on 2.0.30 and 2.1.2, a `../`
   pattern never matches. Bash stays allowed for every runner. The guidance forbids shell
   writes, and layer 2 backs that up whatever tool was used. Each harvest spawn trusts its one
   dedicated write unconditionally (claude `--allowedTools=Write`, copilot `--allow-all-tools`)
   and names the step's framed artifact path, which is nested under its loop and stage.
2. **Git working-tree assertion** — `whiphand` snapshots the working tree before the step runs;
   if anything changed outside the run's own artifact directory, the step fails and names
   what changed. This is the same idea as Archon's `mutates_checkout` field (see "Background"
   above), implemented independently rather than adopted wholesale.

**HEAD is guarded the same way, for every agent step.** Layer 2 only sees the working tree, and
an agent that commits leaves the tree clean: the reviewers after it then review "the commit"
rather than the working tree, and the commit-message step finds an empty index. Prompt wording
alone did not stop it (in one run 4 of 5 stages were committed by the executor itself), so the
engine also records `git rev-parse HEAD` before each agent step and compares it after the step
— after the harvest, for an interactive one, where the tree check runs. If HEAD moved, the step
fails, naming the step and both commits. `allow_commits: true` on an agent step opts out, for
an agent that is meant to commit; the workflow's own `command` steps are never checked, because
committing is what they are for. Nothing is reverted: the failure is loud and the human decides.
A repository with no commits yet counts (its first commit is a move from "no commits"); a
workspace that is not a repository is skipped silently, and git failing where the tree guard's
snapshot worked is a `run:degraded` `git-guard` record, as everywhere else. Each step compares
against HEAD *as it began*, so a resumed run never trips over a commit the interrupted attempt
made — that commit is the human's to have noticed.

**In a worktree run, the main checkout is guarded too.** Every prompt, input and artifact path an
agent sees lives under the workspace's run folder (`<data dir>/runs`, in the main checkout's `.whiphand` for local storage), so an agent can easily take the main
checkout for the project. One planner wrote main-checkout absolute paths into its Verify commands,
and the executor then built and edited the main checkout while the worktree stayed empty. So the
guidance names the worktree and the main checkout, and says the main checkout is not the agent's.
Before every agent and command step, the engine also snapshots the main checkout beside the
execution tree, excluding `.whiphand/` as everywhere else. A step that changed it fails with
`changed the main checkout instead of the run's worktree`, naming the files. A human editing the
main checkout during a run trips this guard as well: what changed is named, and the human decides.

Layer 2 exists precisely because layer 1 can be bypassed by a model that ignores its tool
policy, or by a future adapter whose `toolDenial` capability turns out to be unreliable —
and, for opencode specifically, because a permission quirk on any given release could make
layer 1 quietly weaker than it looks without layer 2 to still catch the result.

## Workflow format

A workflow is a `<name>.yaml` file in one of three scopes (see [Storage and scopes](#storage-and-scopes)).
`whiphand workflow-reference` prints a compact authoring reference compiled into the binary (`crates/whiphand-core/reference/workflow-authoring.md`).
Every step declares a `kind`; a step with no `kind` defaults to `agent`.

### Step kinds

| Kind | What it is | Key fields |
|---|---|---|
| `agent` (default) | An LLM runner invocation | `runner`, `model`, `mode`, `writes`, `prompt`, `output` |
| `command` | A shell command — no runner, no tokens | `run`, `shell`, `cwd`, `env`, `timeout_ms`, `expect_exit` |
| `manual` | A human checkpoint | `title`, `instructions`, `capture`, `show_diff`, `default` |
| `approval` | The same machinery under a clearer name | as `manual` |
| `loop` | A cycle over its own `steps` | `steps`, `until`, `max_iterations`, `on_exhausted` |
| `stages` | Runs its own `steps` once per file in a directory | `items`, `steps`, `max_retries` |

Every kind except `loop` and `stages` may carry `inputs` (artifacts of other steps, injected
as paths, or the reserved `attachments` — see "Attachments", below),
`output` (the artifact it writes — required for `agent`, optional elsewhere) and `verdict`.
Every kind, `loop` and `stages` included, may also carry `enabled: false` (see "Disabling a
step", below). See "Stages", below, for `kind: stages` in full.

`enabled` belongs on a step, not on the workflow — putting it (or any other unknown key) at
the workflow root fails to parse with `workflow: '<key>' belongs on a step, not on the
workflow`, naming the key. This is a root-level allow-list (`name`, `description`, `inputs`,
`on_findings`, `steps`), separate from the per-step misplaced-field diagnostic that catches a
`run:` on a step that forgot `kind: command`: that one maps a field to the single step kind
that owns it, and `enabled` has no single owner — it is valid on every kind — so it cannot be
registered there and gets its own check instead.

A workflow's own `inputs:` map (as opposed to a step's) takes `required`, `prompt`, `default`,
`remember`, and `multiline`. `remember` is a desktop New-run prefill hint — the CLI never reads
it — and without it a new run starts that field blank every time, even if a previous run filled
it in. `multiline` is also a desktop New-run display hint the CLI ignores: `multiline: false`
shows the field as a one-line box instead of the default growing text area. An optional input
the run is not given and that has no `default` is the empty string, so a step can name it and
skip on blank (`[ -n "{{ inputs.lint_command }}" ]`).

```yaml
name: cycle
inputs:
  feature: { required: true, prompt: "What are we building?" }

steps:
  - id: plan
    runner: claude
    model: opus
    mode: interactive
    writes: false
    output: plan.md
    prompt: |
      We are planning: {{ inputs.feature }}
      Work with me on a plan. Do not modify any files.

  - id: fix-cycle
    kind: loop
    until: review          # a body step with verdict: true
    max_iterations: 3
    steps:
      - id: test-fix        # repeats until the tests pass, before 'review' ever runs
        kind: loop
        until: tests
        max_iterations: 3
        steps:
          - id: execute
            runner: copilot
            mode: headless
            writes: true
            inputs: [plan, tests]   # `tests` is later in THIS loop => its previous iteration
            output: execute-report.md
            prompt: Implement the attached plan. This is attempt {{ loop.iteration }}.

          - id: tests
            kind: command
            run: npm test
            verdict: true            # a non-zero exit sends test-fix round again, not a crash
            output: tests.log

      - id: review
        runner: claude
        model: haiku
        mode: headless
        writes: false
        verdict: true
        inputs: [plan, execute, tests]
        output: findings.md
        prompt: Review the diff against the plan.

  - id: sign-off
    kind: approval
    title: "Ship {{ inputs.feature }}?"
    instructions: Check the diff and the findings before this goes out.
    show_diff: true
    inputs: [review]
```

`inputs: [plan]` on a step resolves to the referenced step's artifact path and injects it
into that step's prompt context. Artifacts land under `<data dir>/runs/<run-id>/<output>` as
plain markdown — diffable and committable, not an opaque log.

### Context packs (`context:`)

A reviewer or follow-up agent that gets its inputs only as paths spends its first turns
rereading them, plus the diff and the test log, at full context each turn. `context:` names
what the engine should pack into the prompt up front instead:

```yaml
context:            # workflow level: the default for every agent step
  inputs: inline    # inline | paths (paths = the plain path list)
  diff: true        # true | false | { max_kb: <positive int> }
  tests: tail       # tail | full | none
steps:
  - id: review
    context: none   # this step gets no pack
  - id: fix
    context: { inputs: inline, diff: { max_kb: 64 } }
```

It is valid at the workflow root and on `agent` steps only (elsewhere it is the usual
misplaced-field error). A step's `context` **replaces** the workflow default wholesale, as
`mcp:` and `plugins:` do; `context: none` turns it off. Within a mapping an absent key takes
its default, `inputs: paths`, `diff: false`, `tests: none`, so a mapping turns on only what it
names, and no `context:` anywhere is exactly the prompt without it. An interactive step may set
only `inputs`: `diff` or `tests` on its own `context` is a validation error, and a workflow
default's `diff` and `tests` are dropped for it, since the human session shows the work
anyway. `effective_context` in `types.rs` is the single place that resolves a step's pack.

**What the pack holds.** The runner builds it just before the step starts
(`engine/context_pack.rs`) and the prompt carries it after the task, in place of the input
path list, and before the verdict and artifact instructions, so the prompt still ends with
what to produce. Review findings a loop attaches are then pointed to in the pack, not sent
for. It holds facts, never another step's reasoning beyond the artifacts it declared,
so a reviewer stays independent. No AI is involved, and git is called a fixed number of times.

- `inputs: inline`: each input artifact's text under `### <id>` with its verdict label
  (`### review (VERDICT: FAIL)`) and its path, cut at a line end to 32 KB with a note saying
  so and where the rest is. A file that is not text (an image, an archive) or cannot be read
  stays a path. `paths` is the plain list.
- `diff`: the execution tree's working diff against HEAD (the worktree's, for a worktree
  run), untracked files included and `.whiphand/` left out, from `engine/diff.rs`. Patches
  go in git's order up to `max_kb` (`true` = 60 KB); from the first that does not fit, every
  remaining file is listed with its `+added -removed` counts and the git command that shows
  it (`git diff HEAD -- <path>`, or `git diff --no-index -- /dev/null <path>` for a new file).
  Binary files are named. A git failure, or a tree that is not a repository, becomes a note
  in the pack and a `run:degraded` (`capability: context-pack`); the step still runs. A dry
  run does not gather it (`git add` into the throwaway index writes objects into `.git`);
  the pack says so.
- `tests`: applies to an input that is a `command` step's captured `output`: its verdict,
  the exit code (or that it timed out) from the capture's footer, its last non-empty line, and the last 200 lines (`tail`) or the whole log
  (`full`), either cut to its last 32 KB. That log is then not inlined again as an input.
  No log on disk, no section.
- One closing line names what is included: "Already included above: …; do not re-fetch
  these." A pack that includes nothing has no such line.

`step:start` carries `contextPack: { bytes, truncated? }`, each truncation as `{ part:
input:<id> | diff | tests:<id>, originalBytes, keptBytes }`, so cost changes can be
attributed. Readers that predate it ignore the field.

### Verdicts

`verdict: true` means **this step produces a pass/fail signal instead of failing the run**.
It is uniform across kinds, which is what lets a loop's `until` name any of them:

- an `agent` step's artifact must open with `VERDICT: PASS` or `VERDICT: FAIL`;
- a `command` step's exit code decides, measured against `expect_exit` (default `[0]`);
- a `manual`/`approval` step's answer decides — *continue* passes, *retry* fails.

A step that reports a verdict has done its job: a `verdict: true` command exiting 1 is
recorded as **done** with a FAIL, not as a broken step. Without `verdict: true`, a non-zero
exit fails the run as it always did.

A downstream step's `## Input artifacts` line is labelled with that verdict, when the input
names a step that has one: `- tests: /…/tests.log (VERDICT: FAIL)`. Both PASS and FAIL are
labelled, so a prompt never has to guess whether an attached log is the one that just failed;
`attachments/*` entries, which name a file rather than a step, are never labelled.

### Command steps and shell injection

A `command` step's `run:` goes through **one POSIX shell dialect on every OS**: `/bin/sh` on
POSIX, and on Windows the `sh.exe` (or `bash.exe`) that Git for Windows brings, discovered
by *derivation from the resolved `git`* (`<git>\..\..\usr\bin\sh.exe`, `bin\sh.exe`, then
`bash.exe` in the same places, then `%PROGRAMFILES%\Git`) — never a bare `PATH` lookup for
`bash`, which on a machine with WSL finds `C:\Windows\System32\bash.exe`, a launcher that
runs the command inside the WSL filesystem where the workspace and every path we pass mean
nothing (that path is rejected by name even when found). The step runs with that shell's own
directory first on `PATH`, so Git's coreutils (`uname`, `seq`, `sleep`) are found beside it; a
`shell:` the step names gets no such help. `whiphand doctor` reports the shell it
resolved. With none present, doctor is red and command steps refuse to run, naming the
remediation; agent steps still work. Write command steps for `/bin/sh`: Git's `sh.exe` is bash in
POSIX mode and accepts most bashisms, so on Windows it will not catch a bashism, but the Linux
legs (dash) will.

**Values are data, never syntax.** `{{ }}` in a `run:` line does **not** expand to the value: it
expands to a *variable reference* — `{{ run.name }}` becomes `${WHIPHAND_RUN_NAME}`,
`{{ inputs.base }}` becomes `${WHIPHAND_INPUT_BASE}` — and the shell substitutes it, where it is
data. Parameter expansion never re-parses a value, so a run named `; rm -rf ~` or an input of
`$(touch pwned)` is inert in every context. The reference is unquoted, so as a bare word it
splits and globs like any unquoted shell variable: **quote it the way you would any shell
variable** (`"{{ inputs.base }}"`). Everything else a step declares — `cwd`, `env` values, an
agent prompt — is data we read, not a shell line, so those still get the value itself.

A `{{ run.* }}`, `{{ stage.* }}` or `{{ loop.* }}` naming a field not in the table below is refused
when the workflow is parsed, naming the step and field. It would otherwise stay in the text as
written: a stages glob over it matches nothing, and a prompt hands the agent a literal `{{ … }}`.
Braces outside those three namespaces are not placeholders and stay legal in any field.

Every placeholder has one environment binding, from one table:

| Placeholder | Variable | Exported |
|---|---|---|
| `run.id` / `run.slug` | `WHIPHAND_RUN_ID` / `WHIPHAND_RUN_SLUG` | always |
| `run.name` | `WHIPHAND_RUN_NAME` (an unnamed run's name *is* its id, so it refers to `WHIPHAND_RUN_ID`) | when named |
| `run.dir` | `WHIPHAND_RUN_DIR` — the run folder, absolute with forward slashes | always |
| `run.workdir` | `WHIPHAND_WORKDIR` — the execution tree, absolute with forward slashes: the run's worktree, or the workspace when it has none | always |
| `run.whiphand` | `WHIPHAND_BIN` — the `whiphand` CLI, absolute with forward slashes. Resolved once per run: `WHIPHAND_BIN` already in the environment; else the running executable when it is the CLI; else `whiphand[.exe]` beside it (the desktop's sidecar); else `whiphand[.exe]` on PATH. Agent sessions get it too. When none is found it is not exported, and a step that names `{{ run.whiphand }}` fails before spawn, naming `WHIPHAND_BIN` and installing the CLI | when found |
| `stage.index` / `total` / `id` / `title` | `WHIPHAND_STAGE_*` | inside a stages step |
| `loop.iteration` / `loop.max_iterations` | `WHIPHAND_LOOP_ITERATION` / `WHIPHAND_LOOP_MAX_ITERATIONS` | inside a loop |
| `inputs.<key>` | `WHIPHAND_INPUT_<KEY>` (upper-cased, `-` → `_`) | **only when the step references it** |

An input is exported only when the step's `run`, `env` or `cwd` names it, so "exported equals
referenced" holds by construction. A referenced input over the platform's environment limit
(128 KiB per variable on Linux, 32,767 characters on Windows) fails the step *before* spawn,
naming the input and its size. Two input keys that map to one variable (`a-b` and `a_b`), and two
`inputs:` step ids that map to one `WHIPHAND_ARTIFACT_*` name, are rejected at parse time.

**Three breaking changes**, in the changelog and the README:

1. On Windows the default shell is no longer `cmd.exe`. A workflow that implicitly assumed `cmd`
   must be rewritten for `/bin/sh`.
2. `{{ }}` inside single quotes in `run:` stops expanding: `run: echo '{{ run.name }}'` prints
   `${WHIPHAND_RUN_NAME}` literally. Quote it as you would any shell variable.
3. An explicit `shell:` of `cmd`, `cmd.exe`, `powershell`, `powershell.exe`, `pwsh` or `pwsh.exe`
   is rejected at parse time. Any other explicit shell gets `-c` — the author's own choice, which
   we neither reason about nor test.

**Decision: a whole-command input is run with an explicit `eval`, written by the author.** The
reference renderer never re-parses a value, which is what makes `{{ run.name }}` inert — and it is
also why a workflow whose input *is* a command (the shipped templates' `test_command`, typically
`cd app && npm test`) cannot use the bare reference: `${WHIPHAND_INPUT_TEST_COMMAND}` word-splits
into a command named `cd` with `&&` as an argument. The shipped templates, `whiphand init`'s
scaffolds and this repo's own workflows therefore say so in the `run:` line:
`run: eval "{{ inputs.test_command }}"`.

- **No new capability.** Before this change the input was spliced into the shell line as text, which
  was already code execution; `eval` preserves that, and the difference is that it now happens only
  where the author wrote the word, on an input the author named.
- **The rule for authors:** `eval` an input only when its whole purpose is to be a command someone
  typed. Never `eval` a run name, a stage title, or any free text that arrives from a plan file or
  another step — those stay plain references, which is the invariant-8 guarantee.
- **Considered and not built:** an input flag (`code: true`) that makes the renderer emit the `eval`
  itself, and `sh -c "$WHIPHAND_INPUT_X"`. Both move the trust decision out of the `run:` line the
  author is reading and into schema metadata, and both need a schema addition the plan did not agree
  to. If the explicit `eval` proves too easy to misuse, the flag is the follow-up.
- A blank `test_command` runs `eval ""`, which exits 0 — the templates' comments say so.

A `command` step also reaches its own `inputs:` this way rather than through `{{ }}`
templating: each entry with a recorded artifact is exported as
`$WHIPHAND_ARTIFACT_<ID>` (the id upper-cased, non-alphanumeric characters turned to `_` —
`commit-message` becomes `WHIPHAND_ARTIFACT_COMMIT_MESSAGE`), holding that artifact's path.
An id with nothing recorded yet (a dropped forward reference, a disabled step) exports
nothing, rather than a variable holding the empty string — a distinction a shell script can
tell apart with `${VAR:+...}` but a lie an always-present empty variable could not tell at
all. `attachments` entries are skipped: a command already reaches them at
`"$WHIPHAND_RUN_DIR/attachments"`.

### Attachments

Some things a step needs are awkward to pass as an input string: a screenshot, a log, a HAR
trace. The operator attaches them when the run starts — `whiphand run feature --attach
./bug.png --attach ./server.log`, or the New Run dialog's Attachments field (pick, drop, or
paste an image) — and a step receives them by naming the reserved ref `attachments` in its
`inputs:`:

```yaml
steps:
  - id: plan
    inputs: [attachments]      # every file attached to this run
```

- **Visible in the workflow, never injected.** Only a step that names `attachments` gets
  the files, as one line per file under the prompt's `## Input artifacts` heading
  (`- attachments/bug.png: /abs/…/attachments/bug.png`); a manual or approval step that
  names it offers each file on the review screen. A `command` step reaches them at
  `"$WHIPHAND_RUN_DIR/attachments"` — its `inputs:` is only the declaration there.
- **Refused if nothing reads them.** Attaching files to a run whose enabled steps never
  name `attachments` refuses to start, with a hint naming the fix. A workflow that *can*
  read attachments does not need them: with nothing attached the ref is simply dropped,
  the way a reference to a disabled step is.
- **Reserved.** `attachments` can be neither a step id nor a loop id — a loop id is a
  directory name under the run dir, and would collide with the attachment directory. It is
  exempt from the ordering checks, since the files exist before step one.
- **Always copied.** Before step one the files are copied into `<runDir>/attachments/`
  and recorded in `run.json` (`attachments: [{ name, path, size, source }]`, an optional
  field). A file keeps its basename, sanitized to
  `[A-Za-z0-9._-]` with no leading dot; pasted images become `pasted-N.<ext>`; duplicates
  get `-2`, `-3`, … before the extension, compared case-insensitively. The `run:start` event
  carries the final names, so the CLI's `📎` line and the dialog's chips show exactly what
  the steps will see. A dry run records the list and copies nothing.
- **Capped per file** by `runs.max_attachment_mb` (default 25). Everything that can refuse
  — a missing path, a directory, an unreadable or oversized file, a workflow that reads
  none of them — is decided before the run directory exists, so a refusal leaves no run
  behind. The CLI exits 2; the desktop shows the agent's error inline.
- **Resume sees exactly what the original run saw.** A resume re-reads the list from
  `run.json` and cannot add or change files. A recorded file that is missing from the run
  directory (a copy that failed on a full disk, a hand that deleted it) refuses the resume
  — start a fresh run instead. Retention deletes attachments with their run.
- **A pasted image's stash lives until its run ends.** The New Run form stashes a pasted
  image in `drafts/<draftId>/` beside the app state and deletes the draft as soon as
  `startRun` answers, but the run copies the file only once it has started (after its git
  checks, for a worktree). So `deleteRunDraft` drops the draft from the app state at once and
  removes the stash once every job started from it has ended, successfully or not; a stash no
  running job reads goes at once. A crash in between leaves the directory to the startup sweep.
- **The remote channel takes bytes only.** Over the LAN WebSocket, `startRun` accepts
  base64 attachments and refuses `path` ones, so "copy any file the agent can read into a
  run, then `readArtifact` it" is not a one-call read of the host's disk. There is no
  remote upload UI yet, and the whole `startRun` request must fit the WebSocket's 1 MB
  frame cap (`MAX_FRAME_BYTES`), so a remote run can carry only about 750 KB of files in
  total. A bigger frame closes the connection (code 1009) rather than returning an RPC
  error. Raising the cap would not fix it, because there is no per-run total, so a real
  remote upload needs the staged-upload follow-up.

Attached images render in the desktop's Artifacts tab (and the review screen) because
`readArtifact` takes `encoding: 'base64'` — capped at the larger of 2 MB and
`runs.max_attachment_mb`, where the default `utf8` stays at 2 MB — and the viewer polls the
content-free `statArtifact` rather than re-reading the file. Both are additive: an older
desktop keeps working against a newer agent; a newer desktop against an older agent gets
MethodNotFound for `statArtifact`. They ship as one bundle, so that pairing should not occur.

Whether a runner can actually *look at* an image it is pointed to is the runner's business:

| Runner | Image attachments |
|---|---|
| `claude` | Expected to work: its `Read` tool views PNG/JPEG. Not yet confirmed on a real headless run. |
| `copilot` | Unverified. |

## Cycles

`execute → review → execute → review, until the findings are resolved` is the loop the tool
exists to run, so it is a construct in the workflow rather than a policy in the config:

```yaml
- id: fix-cycle
  kind: loop
  until: review
  max_iterations: 3        # default: config.loop.max_iterations
  on_exhausted: report     # report | interactive; default: the resolved on_findings
  steps: [...]
```

Three rules carry the weight, and all three are deliberate:

- **`until` exits immediately.** When the `until` step finishes with a passing verdict the
  iteration ends there and the loop exits — any remaining body steps are skipped. Put the
  exit check last if you want the whole body to run every time.
- **A reference to a later step in loop L's body means "L's previous iteration".** It
  resolves to nothing on L's first iteration — including when L is nested inside an outer
  loop that has gone round again, so L itself is starting over: the reference is dropped
  there too, even though the outer loop's previous round may have left an artifact from L's
  last run sitting in the run's context. On any later iteration, it is simply dropped when
  there is none — for instance a body step after `until` that a passing or failing iteration
  skipped never leaves an artifact behind, so a sibling's forward reference to it stays
  dropped on every iteration, not just the first. That is how findings feed back into the
  next attempt — visibly, in the workflow, rather than by prose the engine injects.
- **Each iteration keeps its own artifacts.** A body step writes to
  `<runDir>/<loopId>/iter-<n>/<output>`, so iteration 3 cannot erase what iteration 1
  produced, and `run.json` records one entry per *execution*. `inputs: [execute]` still
  resolves to the newest.

`--max-iterations` on `whiphand run` (and the matching field in the desktop's New Run dialog)
overrides every loop's budget for one run, without editing the workflow.

**Resuming an exhausted loop.** A loop that runs out of iterations fails the run the normal
way, but the run stays resumable: `whiphand run --resume <id>` grants every loop the manifest
records as exhausted (its own row `failed`, from `loop:done` with `passed: false`) one more
iteration by default, or `--extra-iterations <n>` to grant `n` (applied to every loop not yet
passed, not only exhausted ones, and warning if none is eligible). The *recorded* budget —
the loop row's own `maxIterations`, which `loop:start` rewrites on every resume — wins over
the workflow's declared `max_iterations` or the config default, so a config edit between runs
cannot silently change the allowance, and each grant becomes the next resume's base. An
absolute `--max-iterations` still overrides everything, including a grant; setting it at or
below what the loop already ran emits a `guard:warning` explaining the otherwise-baffling
instant re-failure, rather than failing silently.

### Nested loops

A loop can contain another loop in its own `steps:` — every shipped workflow does this now,
wrapping an implement/review cycle in an outer loop that repeats until a human sign-off
approves it (see "Sending work back" below). That means the *same* `(stepId, iteration)` pair
recurs once per round of the outer loop, so identity needs a second axis:

- **An execution's identity is its full loop chain**, not just the innermost `(loopId,
  iteration)`. `LoopFrame` carries a `parent` link to the frame it is nested inside — absent
  for a top-level loop, which is what keeps a single-level frame identical to what it always
  was. `ancestorLoops` (`execution-key.ts`) walks that chain into `LoopRef[]` (`{ id,
  iteration }`, outermost first) for whatever is beyond the immediate loop.
- **Artifacts nest one directory per frame**, outermost first: a body step inside `fix-cycle`
  inside `human-review` writes to `<runDir>/human-review/iter-2/fix-cycle/iter-1/<output>`
  during round 2, not to the same `fix-cycle/iter-1/<output>` round 1 already used. A
  single-level loop's path is unchanged.
- **`executionKey`** folds the outer chain into the string key resume and the manifest match
  executions by: `human-review#2/execute#1`. With no outer loops the key is byte-identical to
  before nesting existed.
- **The manifest row schema** (`MANIFEST_VERSION` 4) adds `outerLoops` to a step's row —
  everything beyond the `loopId`/`iteration` pair it already carried, absent outside nested
  loops. A loop's own row carries the same three fields, identified by *its* enclosing loop
  exactly as a leaf step's row is: round 2 of an outer loop gets its own row for the inner
  loop, rather than overwriting round 1's already-`done` one.
- **A run recorded before version 4 is refused on resume if its workflow now has a loop
  nested inside another** — there is no way to tell one round's rows from another's without
  `outerLoops`, so `planResume` throws a `ResumeError` telling the operator to start a fresh
  run rather than best-effort resuming into a state it cannot verify. A single-level pre-v4
  run resumes exactly as it always did: nothing about its identity changed.
- **A forward reference into a nested loop still means that loop's own previous iteration**,
  not whatever the outer loop's previous round left behind. `test-fix` inside `fix-cycle`
  (the shape the shipped workflows use to gate `review` on passing tests or checks) is the case
  this matters for: on round 2 of `fix-cycle`, `test-fix` starts over at iteration 1, and
  `execute`'s reference to `tests` must resolve to nothing there, even though `ctx.artifacts`
  still holds round 1's *passing* `tests.log`. `scopeInputs` resolves this by finding the
  referenced step's enclosing loop's frame — walking a step's own frame outward via `parent`
  when the reference reaches past it — and checking *that* frame's iteration, not just
  whether an artifact happens to be sitting in `ctx.artifacts` already.

### Relationship to `on_findings`

`on_findings` (below) predates loops and still governs a `verdict` step that is **not**
inside one. A verdict step inside an explicit loop is governed by the loop, and
`on_findings` never fires for it; `on_exhausted` reuses the same vocabulary
(`report` / `interactive`) so there is one set of words, not two.

## Stages

`kind: stages` is what a plan too large to review as one diff needs: instead of running its
`steps` body once over one input, like a loop does, it runs that body once per file in a
directory — build stage 1, get it reviewed and accepted, commit it, then move to stage 2 —
so no single review has to hold the whole feature in its head at once.

```yaml
- id: build
  kind: stages
  items: "{{ run.dir }}/plans/*.md"     # templated glob, re-evaluated before every stage
  max_retries: 2                        # default: 2 (so 3 attempts total); non-negative
  steps: [...]
```

**Discovering stages.** `items` is globbed against the run's workdir (`discoverStages`,
`engine/stages.ts`) — or absolutely, as the shipped workflow's `{{ run.dir }}/plans/*.md` is —
and sorted by path with plain `<`, not locale collation — which
would sort `03a-api` after `04-ui` and defeat the point of a letter-suffixed file landing
between two numbered ones. The list is re-globbed before every stage, not just once at the
start:

- **A stage's id is its whole basename minus extension** (`03a-api.md` → `03a-api`), never
  the slug with the leading number stripped — stripping it would collide `01-api` and
  `03a-api` on `api`, and the runner picks the next stage as "the first id not yet
  completed", so the second file would silently never run. The price is that renaming or
  renumbering an already-completed stage file makes it run again under its new id — a
  visible surprise, not a silent skip.
- **A stage's title is its file's first `# heading`**, else its id — most plans open with
  one, and falling back keeps a heading-less file usable instead of blocking the run over it.
- **Re-globbing before every stage** means a file added mid-run gets picked up, and a pending
  file deleted mid-run simply stops appearing (the run moves on to whatever is next) — but an
  id already recorded as completed is never re-run just because its file is now gone. Only
  the *first* glob matters for "no stages at all": it fails the step, naming the pattern,
  if it matches nothing; a later glob emptying out (every remaining stage removed) ends the
  step cleanly instead.
- A stage id containing `@`, `#`, `/` or `\` is refused outright — those would corrupt the
  execution key or a path segment. An id that does not read as `NN-slug` (optionally `NN`
  plus one trailing letter) only gets a `guard:warning`: the convention is what keeps
  ordering obvious, but a stray file that breaks it is not worth stopping the run over.

**Inside a stage.** A step declared in a `stages` step's own body can read the stage
currently running:

| | prompts, manual titles/instructions | a `command` step's shell |
|---|---|---|
| the title | `{{ stage.title }}` | `$WHIPHAND_STAGE_TITLE` |
| the id | `{{ stage.id }}` | `$WHIPHAND_STAGE_ID` |
| the 1-based position | `{{ stage.index }}` | `$WHIPHAND_STAGE_INDEX` |
| how many stages in total | `{{ stage.total }}` | `$WHIPHAND_STAGE_TOTAL` |
| the stage file's path | — | `$WHIPHAND_STAGE_PATH` |

`inputs: [stage]` attaches the stage file itself, the same as any other artifact reference —
real only inside a `stages` body, exactly as `loop.*` is only real inside a loop, so a reader
outside one is refused at validation time rather than left to fail at render time. `stage` is
also a reserved step id, but only in a workflow that actually has a `stages` step: one with
none (every pre-`stages` shipped template) may still declare a real step named `stage`, and
`inputs: [stage]` there keeps resolving to it exactly as before.

**Per-stage scope.** A stage's artifacts, verdicts and findings are cleared between stages —
the next one sees only what existed before the `stages` step began, plus its own work, never
an earlier stage's. A step outside the `stages` step can never read one declared inside its
body (naming it in `inputs:` is refused at validation time: "whose artifacts do not outlive a
stage"), and each stage's own artifacts land under
`<runDir>/<stagesId>/<stageId>/attempt-<n>/<output>` — one directory per attempt, so a
rejected attempt's work is never overwritten by the retry that follows it.

**`allow_paths`.** A `writes: true` agent step may restrict what it is allowed to have
touched: once it returns, any changed path that matches none of `allow_paths`'s globs fails
the step, naming the file. The shipped `develop` workflow's planning step
uses `allow_paths: ["{{ run.dir }}/**"]`, and stays `writes: true` because a `writes: false`
step has its write tools denied outright, so the planner could not write its stage files. The
git guard ignores every path with a `.whiphand` segment, so writes into the run folder never
appear as changes, and the effective rule is "any change to the repository fails the step".

**Where the stage files live.** The shipped workflow's planner writes them to
`<runDir>/plans/NN-slug.md`, not to the repository (`{{ run.dir }}` is the absolute run folder,
the same value as `$WHIPHAND_RUN_DIR`). They are not committed to the branch or the PR — there is
no `plan_dir` input and no `commit-plan` step — and they are deleted with the run when
`runs.max_retained` prunes it. A resume reuses the same run folder, so they survive one. Because
the glob is absolute, a glob metacharacter (`[`, `*`, `?`, `{`) in the workdir path would break
it; that limit is documented, not worked around.

**Gating a stage.** The schema requires every enabled step with `verdict: true` in a
`stages` body — at any depth, including a loop's `until` and a verdict step nested two loops
deep — to be followed, later in document order, by an enabled `manual` or `approval` step
placed directly in the stages body, not inside any loop. The error names the verdict step, the
stages step, and the gate to add. Without one, a failing verdict inside a stage would be carried
past to the end of the body and restored away when the stage was accepted: the run would end
ok without anyone having seen the failure. So a gate only inside the loop, a gate inside a
later loop, a disabled gate, and a verdict step (say a `tests` command) placed after the last
gate are all refused at parse time, and the runner never needs to invent a gate.

Only a gate directly in the body carries the stage's verdict. It needs no `verdict: true`:
*continue* passes and *retry* fails, exactly like a loop's `until` step, because accepting or
rejecting a stage already says which. A gate inside a loop in the body is an ordinary step of
that loop, and its `retry` does not re-run the stage. `retry` at a body-level gate re-runs the
stage from the top. The rejection note is injected as findings into the stage's retry target,
the last `writes: true` agent step before the gate, by the same mechanism a top-level
`on_findings: loop` re-run uses. This can happen up to `max_retries` times (default 2, so 3
attempts total). Once they run out, the stage opens a live triage session seeded with the last
rejection and the run stops, resumable at that stage with one more attempt.

**A loop that runs out inside a stage** does not fail the run. It ends the attempt's work at
that point: the loop and every loop enclosing it inside the stages body stop there, at
whatever round they were in, so an outer review loop does not go round again spending its
budget before a human sees anything. The stage carries on to its next body-level step, which
the rule above guarantees includes a gate. The gate is told once per loop that ran out
("The review cycle 'check-fix' never passed within 3 iterations — its findings are attached."),
and that loop's `until` artifact is put in front of the human even if the gate did not list
it. A loop that sets its own `on_exhausted: interactive` still opens triage and stops the run,
as it does outside a stage. Outside a `stages` step, loop exhaustion is unchanged.

A gate also says "This stage produced no changes." when the tree is exactly as it was when
the stage began, so the human accepts an empty stage knowingly rather than having it skipped.
The claim rests on the same assumption as the diff above: an implementer that commits its own
work leaves an unchanged tree, and the note then says "no changes" about a stage that did the
whole job.
A resumed run leaves that note off for any stage it re-enters: the process can only snapshot
the tree after the earlier process's edits, so an unchanged tree since then proves nothing.
A stage the resume reaches for the first time still gets the note.

**Accepting a stage is authoritative**: it restores the run's own verdict to whatever it was
before the stage started, so a review the human waved through does not also fail the run. A
genuine failure from before the `stages` step began is not erased by it either.

**A stage with no diff is a normal stage.** A stage whose work turned out to need no change
to the tree — a no-op refactor stage, a stage that was already satisfied by earlier work —
still goes through `accept` like any other: the diff the gate shows is simply empty, and
accepting it says "correct, move on" rather than "here is a change". (In the shipped `develop`
its `checks` fail an empty diff, so its `check-fix` loop runs out and hands the stage to the
gate with that log; the human can still accept it.) The shipped workflow's
per-stage `commit` step accounts for this: a bare `git commit` would exit 1 ("nothing to
commit") and fail the run right there, so it checks the index first (`git diff --cached
--quiet && echo … || git commit -F …`) and exits 0 without committing when there is nothing
staged. A real commit failure — a rejecting hook, a bad message file — still exits non-zero
and fails the run loudly, exactly as every later stage's assumption that history is clean
requires; nothing here blanket-forgives a failing commit the way `expect_exit: [0, 1]` would.

**The shipped staged workflow runs unchanged on every OS.** Its per-stage
`commit` step is a POSIX shell line (`$VAR`, `&&`/`||` beside quoted arguments), and command
steps run through a POSIX shell everywhere now — see "Command steps and shell injection" — so the
templates are identical bytes on Linux, macOS and Windows, and the tests that execute them run on
every CI leg.

**Nesting.** A `stages` step cannot sit inside a loop, and cannot sit inside another `stages`
step. A loop's `until` can never name a `stages` step either — `until` needs a non-container
step with a verdict to watch, and a `stages` step is a container. All three are refused at
validation time, before the run ever starts.

**Unattended runs.** `whiphand run --yes` (and `--resume --yes`) refuses a workflow with a
gate inside a `stages` step that carries no explicit `default: continue` or
`default: abort` — the ordinary default of taking `continue` would otherwise let an
unattended run wave through every stage unread, the exact thing `stages` exists to prevent.
A gate outside any `stages` step is unaffected; `--yes` has always been allowed to answer it.
`default: ask` counts as explicit: `--yes` never answers such a gate (see *Human steps*).

**Resuming.** A resumed run skips every stage already accepted and restarts the one that was
left unfinished, resuming at whichever attempt was in progress. If that attempt was
interrupted (the process died mid-attempt) rather than rejected at the gate, its implementer
is told a previous attempt was interrupted and to reconcile whatever it left in the tree,
rather than starting from a clean slate that is a lie. A stage that went all the way to a
triage session after exhausting `max_retries` is granted one attempt beyond what it used,
replacing `max_retries`' count for that stage only. Attempts that are already over (an accepted stage, an attempt a
gate already rejected, a stage handed to triage) are only replayed to restore their verdicts.
Their loops replay at exactly the budget and rounds the manifest recorded, whatever
`--max-iterations` or `--extra-iterations` say, so a resume never spawns an implementer inside
work a human has already answered.

### Deterministic stage checks (`whiphand check-stage`)

An AI reviewer should not spend turns on mechanical facts: did the stage change anything, did
it stay in its files, does the report say what really changed, do its tests pass. `whiphand
check-stage` checks those for no tokens, so a workflow can run it as a `command` step with
`verdict: true` before any reviewer starts, and send a failure straight back to the executor
with a precise log. It is a hidden subcommand (left out of `--help`), called from a step as
`"{{ run.whiphand }}" check-stage …`. The parsing and comparing live in
`whiphand_core::stage_check`, unit-tested and reusable by the engine and the desktop; the
subcommand is the I/O around it.

```
whiphand check-stage --collect [--run-dir <dir>]
whiphand check-stage [<stage file>] [--report <file>] [--run-dir <dir>] [-C <work tree>]
                     [--approved-by <gate step id>] [--require-stage]
```

Each input defaults to what a command step inside a `stages` body already exports:
`<stage file>` to `$WHIPHAND_STAGE_PATH`, `--report` to `$WHIPHAND_ARTIFACT_EXECUTE` (the step
lists the executor, `execute`, in its `inputs:`), `--run-dir` to `$WHIPHAND_RUN_DIR`, and `-C` to
the current directory, which is the step's work tree. Exit 0 when every check passes, 1 when any
fails, 2 on a usage error or a miswired step: no run folder, no `verify.lock`, no `run.json` or
no row for the `--approved-by` step, a stage file that cannot be read, or no stage file at all
under `--require-stage` (without it, no stage file skips the stage checks). A miswired step
prints each problem as `[ERROR] …`, checks nothing and ends `VERDICT: FAIL`. A `verdict: true`
command step reads any non-zero exit, 2 included, as FAIL; the distinction is for the log, and
for a workflow that wants to tell the two apart.

**Section formats are strict**, so a check fails precisely instead of guessing. Lines may end in
`\n` or `\r\n`, a `\` in a path reads as `/`, and a heading inside a fenced block is not a heading.

- A stage file's `## Files`: one path or glob per line, relative to the repository root, a `- `
  (or `* `) bullet allowed, a path holding spaces in backticks. A plain path matches itself
  and, if it is a directory, everything under it, compared case-sensitively; this is tried
  first, so a path holding glob characters (`app/[id]/page.tsx`) still matches itself. Failing
  that, an entry with `*`, `?`, `[` or `{` matches as a glob, the way `allow_paths` does: `*`
  and `**` skip dotfiles, and on Windows and macOS globs compare case-insensitively. Anything
  else on the line (`src/a.rs (new)`), an absolute path, `..`, a code block or an empty list is
  an error naming the line.
- A stage file's `## Verify`: exactly one fenced `sh` block and nothing else in the section. One
  command per line, a trailing `\` continuing it onto the next; blank lines and `#` lines are
  skipped. An empty block means the stage has no command. A heredoc (`<<`) is refused: its
  body lines would run as commands of their own. So is a line holding a character a terminal
  does not print as text (a C0 control other than tab, such as ESC or a lone CR; DEL; a C1
  control; a bidi override, isolate or mark, U+061C, U+200E–U+200F, U+202A–U+202E and
  U+2066–U+2069; a zero-width or line-separator character, U+200B–U+200D, U+2028–U+2029,
  U+2060–U+2065 and U+FEFF): it could make the line the human approves look like another
  command.
- An execute report's `## Changed`: one file path per line, like `## Files` but no globs or
  directories, compared with the changed paths exactly (case-sensitively). It may be empty.
  A rename counts as both its old and its new path, so both belong in `## Changed`, and both
  must be covered by `## Files` (or explained under the deviations).
- An execute report's `## Deviations from the plan` (any `## Deviations…` heading): free text.
  A changed path counts as named there when it appears as a whole path, not as part of a longer
  one.

**`--collect`, at the end of planning.** Reads every `*.md` in `<run-dir>/plans/`, the stage
files the shipped planner writes, in the order the `stages` step runs them. It fails when there
are none, and when any stage file's `## Files` or `## Verify` cannot be parsed, listing every
such section of every file. Otherwise it writes two files to the run folder (not `plans/`,
where every `.md` becomes a stage) and prints the first:

- `verify.md`: for the human approving the commands, every stage's Verify commands grouped by
  stage (`## <id>: <title>`, the source file, then the commands in a `sh` block, or "No
  commands.").
- `verify.lock`: JSON, `{ "version": 1, "stages": [{ "id", "file", "sha256", "commands" }] }`,
  where `id` is the stage id (the basename minus its extension, as the `stages` step names it),
  `file` its name in `plans/`, and `sha256` the hex SHA-256 of the stage file's bytes.

A failing `--collect` removes both files first, so the lock of an earlier approval cannot
outlive a plan that has since changed.

**Why the lock alone proves nothing, and what does.** `verify.lock` sits in the run folder,
which the git guard ignores, and the executor is a `writes: true` agent with a shell and
`$WHIPHAND_BIN`: it could edit its stage's `## Verify` and run `check-stage --collect` again, or
edit the lock and recompute the hashes, and the lock would agree with itself. So the approval
is recorded where the executor's writes do not stick: the gate after `--collect` (an approval
with `default: ask`) carries `attest: ["{{ run.dir }}/verify.md", "{{ run.dir }}/verify.lock"]`,
and the engine records both files' SHA-256 on the gate's row in `run.json` when a human answers
*continue* (see *Recording what was approved*). That ties what the human read (`verify.md`) to
what is frozen (`verify.lock`): both come from one `--collect`, and both hashes sit on one
answer. The checks step passes `--approved-by <that gate's id>`. check-stage takes the step's
**latest** row, so a later retry voids an earlier approval, and fails the `approval` check
unless that row is `done` with an attestation ("the latest answer to '<step>' was not an
approval"), if the step attested a file other than the lock, or if the lock's current SHA-256
differs from the attested one. The lock is the check that matters; the `verify.md` attestation
is the record of what was shown, and when the gate attested a `verify.md` beside the lock,
`approval` also fails if that file no longer matches or cannot be read.

Only the engine's journal writes `run.json`: it holds the manifest in memory and rewrites the
whole file, atomically, on every event it records and on its heartbeat. The executor's own
`step:done` and the checks step's `step:start` are such events, so an edit an executor makes to
`run.json` during its step is overwritten before the checks step spawns. (An edit that sets the
run's `status` to anything but `running` makes the next heartbeat treat the lease as lost,
which stops writes and cancels the run, so it fails the run rather than passing a check.) The limits, stated
plainly: an agent with an unsandboxed shell could still forge `run.json` while the checks step
itself runs, or edit it while the run is stopped, since a resume loads `run.json` from disk. The
protection is aimed at the realistic failure, an executor that "fixes" a failing Verify command
by rewriting the stage and the lock to match: that now fails `approval`.

**The checks.** Every one runs and every failure is reported, not just the first:

1. *Diff*: the work tree's repository against HEAD, untracked files included, both sides of a
   rename, `.whiphand` paths left out (the diff `context: diff` uses). Empty fails: the stage
   changed nothing.
2. *Scope*: every changed path must be covered by the stage's `## Files`. A path outside it
   passes only if the report names it under `## Deviations from the plan`; the log lists it as
   `[explained]`, and the reviewer judges whether the reason holds. Any other path fails.
3. *Changed*: the report's `## Changed` against the changed paths; a path missing from either
   side fails, named.
4. *Approval* (with `--approved-by`): `verify.lock` against what the gate attested, above.
   Without the flag it is `[skipped]` and the lock is taken as it stands.
5. *Stage file*: its SHA-256 against `verify.lock`. A stage file edited after collection fails
   (stage files live in the run folder, which the git guard ignores, so an executor could edit
   them), as does a stage the lock does not hold.
6. *Verify*: each of the stage's commands **from `verify.lock`**, never from the stage file, run
   in the work tree through the shell command steps use (`/bin/sh`, Git for Windows' `sh.exe` on
   Windows, its directory first on `PATH`), one `sh -c` each, its output passed through and its
   exit code logged. A non-zero exit fails. When the *approval* check failed, none of them
   runs (`[skipped] verify: the lock is not the approved one`): a lock no human approved
   holds commands nobody has read.

With no stage file (no argument and no `$WHIPHAND_STAGE_PATH`, as in a workflow without
stages) the scope, stage-file and Verify checks are `[skipped]` and only the diff and the report
are checked.

The output is plain lines a human and an agent both read: `[ok]`, `[FAIL]`, `[explained]` or
`[skipped]`, the check's name, then what it found. A Verify command's own output sits between
`$ <command>` and its result line. The log ends with every failure listed again, so a tail holds
them, then `VERDICT: PASS` or `VERDICT: FAIL`.

## Agent restrictions

`mcp:` and `plugins:` (workflow level, overridable per agent step) narrow what an agent step
may use. The user-facing description is in the README; this is why it works the way it does.

**Resolution.** `engine/restrictions.rs` holds one pure `resolve(workflow, step)`, so the
precedence lives in a single place: the step's setting if present, else the workflow's, else
unrestricted. A step *replaces* the workflow default and never merges with it — merging would
make `allow: []` on a step impossible to express, and "this step has no tools" must be
writable. Workflow-defined `mcp.servers` are on only when a resolved `allow` names them, so
declaring a server is not the same as granting it. `apply` then checks the policy against the
runner's listing; an allowlisted name found in neither place fails the step before spawn
(`MissingServers`), because silently dropping it would run the step with less than the
author intended. The result is carried on `RunCtx` per step id and adapters only read it.

**Enforcement differs per runner.** Claude can take an exact server set (`--strict-mcp-config`
with a per-step `--mcp-config=<file>`; the `=` form because the flag is variadic and would
swallow the prompt) and per-plugin `enabledPlugins` in `--settings`. Strict mode drops every
server not in the file, plugin servers and claude.ai connectors included, and connectors have
no readable definition to copy, so a deny can't be built from it. A deny instead blocks the
named servers' tools with `--disallowedTools=mcp__<name>`: the servers still start, nothing
else changes, and no listing is needed. A headless allow also adds `mcp__<name>` to
`--allowedTools`, since a tool nobody can approve is refused at call time. Copilot and opencode
only add and switch off, so an allowlist is *simulated*: every configured server not in the
allowlist is disabled (`--disable-mcp-server` and `--disable-builtin-mcps` on copilot;
`{ enabled: false }` entries in `OPENCODE_CONFIG_CONTENT` on opencode), and a deny disables
just the named ones. That needs the runner's server list, so when it can't be read an
allowlist is spawned as far as known and reported as a degradation. Neither copilot nor
opencode has a per-session plugin switch, so a `plugins:` restriction there is a degradation
only; whiphand's own await-state plugin is mounted regardless and is never listed. All of
these gaps use one degradation id, `agent-restrictions`, and a step's reasons travel in one
event, since the journal keeps the first per (capability, step). A listing that could not be
read in full counts as unavailable: enforcing from one that may lack entries would look exact
without being so, while the editor still offers the names it did get.

**References, not values, in workflows.** Workflow files get committed and each run snapshots its
workflow, and resume re-parses that snapshot, so redacting it would leave a resumed run with
`<redacted>` as a token. So credentials are `${NAME}` references, expanded by one function
(`restrictions::expand_mcp_references`) on `apply_restrictions`' own copy of the policy, before any
adapter sees it. `ctx.restrictions` and the snapshot keep the reference, and a resume resolves it
again. Whiphand expands rather than leaving it to the runners because Claude passes a missing
`${X}` through as literal text and starts the server anyway; the check has to happen here, and it
then works the same on every runner. Definitions copied from a runner's own config aren't expanded.

**The workspace secret store.** `secret_store.rs` keeps values in `secrets.yaml` under the per-user
workspace folder for both storage modes, since a local workspace's data dir is inside its repository.
Only the marker decides storage, so the file doesn't change a workspace's mode. It records its
workspace because two can share a `<basename>-<hash6>` key, and one must never read or overwrite the
other's values. The store's errors don't repeat the YAML parser's message, which can quote a line of
the file. The RPCs answer with names only and are left out of `REMOTE_METHODS`. A private file was
chosen over an OS keychain so desktop, CLI, TUI and headless Linux behave the same; it isn't
encrypted, and agents run as the same user.

**Server definitions are credentials.** They carry `env` and `headers`, so the per-step config
files are written owner-only and removed when the step ends, and `spec::redact_spawn_event`
replaces their content (and opencode's `mcp` config) where core emits `step:spawn`. Every event
passes through there on its way to `events.ndjson` and the clients; the launcher is handed the
spec itself.

**Discovery never starts a server.** The listing of configured servers and plugins is read
from each runner's config (`adapters/harness_catalog.rs`), never taken from `claude mcp list`
or `opencode mcp list`: those connect to every server to report health, which would launch
arbitrary processes (and spend network and credentials) just to answer a question about
configuration. Copilot's `mcp list --json` is used because it reads config only, with a
config-file fallback. A listing records its `source` (`live`, or `unavailable` with a note);
a runner that can't be asked is `unavailable`, not an error. Only steps whose policy is
restricted trigger a listing.

**Definitions never cross the RPC.** `listMcpServers` / `listPlugins` return names, origin
and enabled state only — never a server's `command`, `args`, `env`, `url` or `headers`, which
hold tokens. The desktop editor needs names for its pickers and nothing more. Definitions are
copied from config into the per-step file inside the engine process.

## Per-run restriction overrides

One run can change what `mcp:` and `plugins:` allow without editing the workflow file.
`engine/run_overrides.rs` holds the types and the patch.

**Four modes**, set per target and per kind (`mcp`, `plugins`): `all` (no restriction, even
where the workflow has one), `inherit` (steps only: drop the step's own setting, so it uses the
workflow's), `allow` and `deny` with a list of names. An empty allow list means none. A kind
that is not set stays as the workflow wrote it.

**Targets.** The workflow target changes the workflow-level setting; a step with its own
setting still replaces it. A step target changes one agent step, at any depth, loop and stage
bodies included. An unknown step, or one that is not an agent step, is refused before the run
starts. `mcp.servers` is never changed, so an `allow` can turn on a server the workflow
defines but does not allow.

**The snapshot is patched.** The override is applied to the parsed workflow before anything
reads it, so the run's `workflow.yaml` snapshot holds the result and restriction resolution
needs no notion of overrides. The workflow file is not touched.

**Record and resume.** `run.json` keeps what was set in `restrictionOverrides`. A resume
without overrides keeps the patched snapshot. A resume with some applies them to that
snapshot and merges them into the record: per target and kind the later value replaces the
earlier one, and the rest is kept.

**Desktop.** The New run form's Advanced tab has an "MCP servers and plugins" section,
and the run detail offers "Resume with different MCP servers and plugins…".

**CLI.** `whiphand run` takes `--mcp <[STEP=]SPEC>` and `--plugins <[STEP=]SPEC>`, for a new
run and with `--resume`; both repeat. Without `STEP=` the target is the workflow. `SPEC` is
`all`, `inherit`, `none` (an empty allow list), `allow:a,b` or `deny:a,b`, for example
`--mcp implement=allow:playwright`. A malformed value, an empty name, or the same target and
kind given twice is a usage error. The TUI has no equivalent.

## Built-in tool allowlists (`tools:`)

Every spawn pays for the tool definitions and system prompt sections its runner loads,
whether the step uses them or not: measured on one claude install, a headless spawn
carried ~30.6k prompt tokens by default and ~9.0k with a built-in tool allowlist,
plugins and MCP off and `--exclude-dynamic-system-prompt-sections`. A reviewer needs little
more than read, search and the shell. `tools:` on an agent step lists what it gets.

**A runner-neutral vocabulary.** The names are families, not any runner's tool names:
`read`, `search`, `edit`, `shell`, `web`, `task`. The runners name and split their tools
differently, and copilot's own set even changes with the model (`edit`/`create` or
`apply_patch`, `grep` or `rg`) and the OS (`bash` or `powershell`), so a workflow naming
one runner's tools would not survive a change of `runner:`. There is no workflow-level
default: lean defaults belong to the shipped workflows, step by step. Each adapter maps:

| `tools:` | claude `--tools` | copilot `--available-tools` | opencode permission denied on `*` when left out |
|---|---|---|---|
| `read` | `Read` | `view` | `read` |
| `search` | `Grep`, `Glob` | `grep`, `rg`, `glob` | `grep`, `glob` |
| `edit` | `Edit`, `Write`, `NotebookEdit` | `edit`, `create`, `apply_patch` | — (see below) |
| `shell` | `Bash`, `PowerShell` | `bash`, `powershell` and their `read_`/`write_`/`stop_`/`list_` companions | `shell` |
| `web` | `WebFetch`, `WebSearch` | `web_fetch` | `webfetch`, `websearch` |
| `task` | `Task` | `task`, `read_agent`, `list_agents`, `write_agent` | `subagent` |

**The artifact stays writable.** Every step writes its artifact with its runner's
file-writing tool, and a shell heredoc is no substitute (see "Read-only enforcement"). So
that tool is always on the list whatever `tools:` says: `Write` on claude, `edit`, `create`
and `apply_patch` on copilot, and opencode's `edit` permission is never denied by `tools:`.
Where it may write is still `writes:`'s business, enforced as before: a read-only step's
`Write(//<artifact>)` settings rule on claude, `--allow-tool=write(<artifact>)` on copilot,
the run-directory `edit` rule on opencode. `tools:` is a token control, not a permission:
leaving out `edit` only drops claude's `Edit` and `NotebookEdit` and changes nothing on
copilot or opencode, so `writes: false` is how a step is kept from editing.

**Runner extras go too.** Tools outside the six families have no name to list, so a step
with `tools:` loses them: claude's `Skill`, `TodoWrite` and `ToolSearch` among others,
copilot's `skill`, `update_todo` and `store_memory`. That is part of the saving; a step
that needs one should leave `tools:` out.

**Interactive steps keep the shell** (claude's `Bash` and `PowerShell`, copilot's shell
tools, opencode's `shell`), because the session ends with the agent touching its end
marker, and the tool that asks the human (`AskUserQuestion`, copilot's `ask_user`), which
planning sessions rely on. The harvest of an interactive step gets the same list as the session it
resumes, so its prompt prefix, and the cache, stay the same.

**Claude.** `--tools=<list>`, in the `=` form because the flag is variadic and would
swallow the prompt. A headless step with `tools:` also gets
`--exclude-dynamic-system-prompt-sections`, which moves the per-machine sections (cwd,
git status, memory paths) out of the system prompt so it caches across runs; interactive
sessions and harvests don't, so a resumed session's system prompt is unchanged. Both
spellings were checked against `claude --help` (2.1.337), and a spawn's `init` event
showed exactly the listed tools. `PowerShell` and `AskUserQuestion` are in the CLI's tool
table; a name with no tool in the session (PowerShell off Windows, AskUserQuestion under
`-p`) is dropped without an error.

**Copilot.** `--available-tools=<comma list>` takes exact tool names: the `read`/`search`/
`shell` aliases its custom agents accept are reported as `Unknown tool name in the tool
allowlist` and dropped (checked on 1.0.121, whose `session.info` event lists the tools it
disabled). An unknown name is only noted, so every model's and OS's variant is named. The
list also hides every MCP tool it does not name, so it names the step's MCP servers too (a
server name keeps all its tools): those an `allow` names, or else every server in copilot's
listing plus its builtins, minus a `deny`. When that listing can't be read in full the
allowlist would silently cut the step's MCP tools, so it is left off and the step runs with
copilot's defaults, reported as `run:degraded` with capability `tools`. A listing read from
copilot's config files, because `mcp list --json` failed, counts as not in full: it lacks
the servers copilot's plugins bring. One listing serves both the MCP flags and this list.

**Opencode.** Its agent config has no allowlist, only per-tool permissions: each tool
permission `tools:` leaves out gets a `deny` on `*`, ahead of the existing rules, so the
run-directory `edit` allow and the interactive marker's `touch` allow still win.
Permission actions are 2.x's own (`opencode debug agents` shows them). A step without
`tools:` gets no extra flag or rule on any runner: its argv and config are byte for byte
what they were.

## Step limits (`timeout_ms`, `max_budget_usd`)

Two optional agent-step fields bound what one step may take. A step with neither spawns
exactly as before: no extra flag, no extra event.

**`timeout_ms`** means what it does on a command step. A headless step's spawn that runs
past it is cancelled the same way, so the frontend's process container ends the runner's
whole tree (`kill(-pgid)` on POSIX, the Job Object on Windows); the step gets a
`step:timeout` event and fails with `agent step '<id>' timed out after <n>ms`. It is
refused on interactive steps when the workflow is validated: the human ends the session, and
`harvest_timeout_ms` already bounds the harvest.

**`max_budget_usd`** caps what the step's execution spends, counting every attempt of it in
the run: a stage retry, an `on_findings: loop` retry and a resume all land on the same
manifest row, while each loop round and each stage has a row, and a budget, of its own. A
row's `progress` only shows its latest attempt (a retry starts it over), so before it does,
the journal moves the cost it showed into the row's `earlierCostUsd`; a resume does the same
for every row it resets. A row's recorded cost is `earlierCostUsd` plus `progress.costUsd`
(`row_cost_usd`, which a run-level total can sum over rows), and only USD counts: a spawn
that reports none, like every copilot spawn, adds nothing. Every spend figure counts it the
same way: a step's pill, a stage's rollup and the run total (`sum_rows` in core,
`sumRows` in the desktop, whose live fold carries a replaced attempt's cost the same way)
add each row's `earlierCostUsd` to its cost, so what the screen shows is what the budget
counted. Earlier attempts' tokens are not kept, only their cost.

- **Before each spawn** the engine subtracts the row's recorded cost from the budget. With
  nothing left (under a hundredth of a cent) the step fails before spawning, saying so;
  otherwise the rest goes to the adapter (`ctx.budgets`). An interactive step checks before
  its session too, so no one works in a session whose harvest cannot run.
- **Claude** takes the rest as `--max-budget-usd <usd>` on a headless step and on a harvest
  (rounded down to a hundredth of a cent); the flag works with `-p` only, so the session
  itself is uncapped. A run that reaches it ends with a `result` whose `subtype` is
  `error_max_budget_usd` (`is_error: true`, the reason in `errors`, exit 1; checked on
  2.1.337), and the step fails as `stopped at its max_budget_usd`.
- **After the step's last spawn**, on every runner, a recorded cost over the budget fails
  the step (`went over its max_budget_usd`), whatever the exit code. This is the only check
  opencode gets.
- **Degradations.** Where the runner itself caps nothing, the step gets a `run:degraded`
  with capability `budget`: opencode (checked afterwards), copilot (premium requests, not
  USD, so never checked and never failed for cost), and every interactive session (claude's
  transcript has tokens but no cost, so only the harvest's spend counts).

Both limits fail the step the ordinary way, so the run is resumable from it. A resumed
step still counts what its earlier attempts spent: if they used the whole budget, it fails
again before spawning.

## Fallback model (`fallback_model:`)

An agent step pinned to one `model:` fails outright when that model is overloaded or
unavailable. `fallback_model: <name>` (agent steps only, validated like `model:`: optional
text, blank = absent; there is no workflow-level default, as there is none for `model:`)
names a model the runner may switch to instead. A step without it spawns exactly as before.

- **Claude** gets `--fallback-model <name>` right after `--model`, on every spawn of the
  step: a headless step, an interactive session and its harvest. claude 2.1.337's `--help`
  lists the flag without the "only works with --print" note its print-only flags carry, and
  the interactive session reads the same option. The value goes through as written, so
  claude's own comma-separated chain (`sonnet,haiku`) works too; claude retries the main
  model at the start of each turn.
- **What was used** needs nothing new: a `result`'s `modelUsage` is recorded per model (see
  "Headless step progress"), so a turn the fallback served shows as a second model there.
- **Copilot and opencode** have no such flag (neither `--help` lists one). The step runs on
  its `model` alone and gets a `run:degraded` with capability `fallback-model`, emitted
  before it spawns.

## Run budget (`budget:`, `--max-cost`, `--extra-budget`)

`budget: { usd: <n> }` at the workflow root caps what a whole run may record spending;
`whiphand run --max-cost <usd>` (the desktop's New Run "Max cost (USD)") replaces it for one
run by setting the workflow's `budget` before the run starts, so the run's `workflow.yaml`
snapshot holds the value it ran with. The engine records that value in the manifest as
`budgetUsd` when the run starts; a resume reads it from there, never from the workflow file. A
workflow without `budget:` and a run without `--max-cost` have no `budgetUsd`, check nothing
and emit nothing extra.

- **What counts.** The run's recorded cost is `row_cost_usd` summed over every manifest row
  (`RunJournal::run_cost_usd`): every step, loop round and stage, every attempt, a resume's
  earlier attempts included (`earlierCostUsd`). It is the figure the run total on screen shows.
- **Before every agent spawn** (headless, interactive session, harvest, a dry run's, and the
  `on_findings: interactive` triage session) `price_spawn` compares it with the budget. With
  nothing left (under a hundredth of a cent) the run stops instead of spawning: a `run:error`
  with `reason: "budget-exhausted"`, blaming the step about to spawn, and `run:done` with
  `ok: false`. The run is `failed`, as an exhausted loop's is, and resumable; no new run
  status was added, so the CLI, TUI and desktop treat it as any failed run, while the
  manifest's `error.reason` tells a budget stop apart (the desktop uses it, below). A step that
  fails on its own `max_budget_usd` records `reason: "step-budget"` the same way, and a stop
  where both ran out at once records `reason: "run-and-step-budget"`, its message naming both
  ("run budget and step 'x''s max_budget_usd exhausted: …").
- **Claude** gets the run's remainder as `--max-budget-usd`, or the smaller of it and the
  step's own remainder when the step has `max_budget_usd` (`ctx.budgets`), so one spawn
  cannot overshoot the run budget by more than claude's own check allows. Other runners take
  no cap; their spend is counted before the next spawn. In a claude workflow the budget is
  therefore usually reached by claude stopping itself (`error_max_budget_usd`), not by the
  check before a spawn. The engine remembers which remainder was the cap it passed
  (`run_capped`, the run's on a tie or without a step budget), and `over_budget` after the
  spawn stops the run as `budget-exhausted` when that cap was the run's, or when the run
  budget is used up now; as `run-and-step-budget` when the step's own budget is used up as
  well (a tie, or an opencode step going over its budget as the run's runs out); only a stop
  at the step's own remainder alone, or a recorded cost over `max_budget_usd` with run budget
  left, is `step-budget`. The label is for people; a resume does not rely on it (below). A spawn that succeeds and merely brings the run to its
  budget is kept: the next spawn's check stops the run. Every budget failure message ends
  with the `--extra-budget` resume hint.
- **Unknown cost.** A copilot spawn (premium requests, not USD) and an interactive session
  (its cost is not recorded; a claude harvest's is) count $0. The first such spawn of a run
  with a budget gets one run-level `run:degraded` with capability `run-budget`, never more
  than once per run, and only for a spawn that passed its price check, so a run stopped
  before spawning reports nothing.
- **`--resume --extra-budget <usd>`** (`resumeRun`'s `extraBudget`;
  `ResumePlan::grant_extra_budget`) raises, by that amount, every budget that is exhausted at
  the stop, whatever the stop's label: the recorded `budgetUsd` when the run's recorded cost
  leaves nothing of it, and the allowance of the step the run stopped at (`error.stepId`) when
  it has `max_budget_usd` and its row's cost leaves nothing of `max_budget_usd +
  extraBudgetUsd` — that failed row's `extraBudgetUsd` grows, and the engine counts the
  execution's budget as `max_budget_usd + extraBudgetUsd`. (Resume runs the workflow
  snapshot, so without this such a step could never be resumed past.) So one grant continues
  a run whose two budgets ran out together, and a step-only or run-only stop raises only its
  own limit. When neither is exhausted (the run stopped for another reason), the run budget is
  raised if there is one, since that is what was asked for. Both live in the manifest the resume reopens, so they
  persist and a later grant adds to them; a later loop round or stage, which has a row of its
  own, starts from the plain `max_budget_usd`. The `workflow.yaml` snapshot keeps the
  `budget.usd` the run started with: after a grant, `run.json`'s `budgetUsd` is the
  authoritative figure. With no budget to raise, the grant only warns that it had no effect,
  as `--extra-iterations` does.
  `--extra-budget` without `--resume`, and `--max-cost` with it, are usage errors. A budget
  stop resumed without extra budget stops again before its first spawn.
- **On screen.** The run total, stage rollups and step pills sum each row's cost through the
  same `row_cost_usd` (`sum_rows` in `run_tree.rs`; the desktop's `spend.ts` uses the same
  formula), so the total shown is the figure the budget checks.
- **Desktop.** For a run whose `error.reason` is a budget stop, Resume opens "Resume with
  more budget" (an amount, sent as `extraBudget`) instead of resuming as is; the menu offers
  the same for any run with a budget. The TUI has no budget field or extra-budget resume yet.
- **Not counted:** the auto-naming spawn. It is opt-in (`runs.auto_name`), runs once per run
  before the first step, and records no cost on any row, so there is nothing to check it
  against.

## Cost report (`whiphand report`)

`whiphand report [--since <date>] [--workflow <name>] [--csv] [-C <dir>]` answers "which steps
cost what, across runs" without spending anything: it reads the `run.json` of every run under
the workspace's runs folder (`runs_dir`, the folder every run reader uses) and nothing else.
No runner is called, nothing is written, and an abandoned run is not repaired (it reads the
way `run_history` does, not `list_runs`). It is CLI-only by design: the app shows each run's
own spend on its run page, and the report is for a terminal or, with `--csv`, a spreadsheet;
`ui-actions.ts` marks it `exempt:cli-only-cross-run-report`.

Each `run.json` is read with `parse_manifest`, the schema the run readers use. A run folder
with no `run.json`, or one that cannot be read, is not JSON or is not a manifest, is skipped
with a `⚠ skipped run <id>: <why>` line on stderr, and the report goes on. Dry runs are left
out. `--since` keeps runs whose `startedAt` is at or after an ISO date or date-time (a bare
date is midnight UTC, and so is a date-time without a zone: `date_parse` reads it as UTC, where
JS's `Date.parse` would read it as local time) or within an age back from now (`12h`, `7d`, `2w`); `--workflow` keeps
one workflow's runs. A `--since` that is neither is a usage error (exit 2).

There is one line per workflow and step id, folding every run and every execution row of
that id (each loop round, stage and attempt is its own row). Workflows are sorted by name,
steps in the order they first appear, oldest run first. `stages` rows add no line of their
own, since their attempts are counted on their body steps. The columns:

- **runs**: the runs in which the step ran at least once.
- **spawns**: the step's executions. A row that ran (status not `pending` or `disabled`)
  counts one, and a row a resume reset after it had run (`attempted`) counts one more. A
  gate's execution is its ask.
- **retries**: the spawns that ran something again. That is every execution of a row in a
  stage's second or later attempt (its own stage, or a stage among its `outerLoops`), plus a
  row's run after a resume.
- **rejected**: `manual` and `approval` rows answered *retry* (verdict `fail`) or *abort*
  (failed with exit code 1). A gate answered *continue* whose `attest:` then failed also ends
  with exit code 1, so it counts too: `run.json` does not tell the two apart.
- **fix rounds**: on a `loop` line only, the rounds past the first (`iterations − 1`) summed
  over the loop's rows. For factory's `ci-loop` these are the CI fix rounds. A loop line
  leaves spawns, retries and rejected blank, and every other line leaves fix rounds blank.
- **cost, turns, input, output, cache read, cache write**: `run_tree::sum_rows`, the totals the
  run page and the TUI show. Cost is `row_cost_usd`, so every attempt counts
  (`earlierCostUsd`); turns and tokens are the latest attempt's on a reused row, since earlier
  attempts' tokens are not kept. A figure no execution reported shows `—` in the table and
  is empty in the CSV, never `0`. That happens with copilot or opencode tokens, a command or
  gate, or a run recorded before usage. Executions without usage still count in spawns,
  retries and rejected, and they add nothing to the sums. A figure that only some of the
  line's rows reported (say, a step run by claude in one run and copilot in another) is marked
  `*` in the table, under a footnote saying so. The total line marks a figure where some line's
  own figure is partial, or where a line that reported usage did not report that counter (one
  step's claude tokens beside another's copilot cost). Gates and commands report nothing and
  do not mark it.
- **usage reported** (CSV only, after `spawns`): the executions whose row reported any usage
  counter, so a consumer can tell a partial sum from a complete one.

The table ends with a total line (matched runs, the column sums). Under it, `—` is explained,
and two footnotes appear only when they apply: `*` for partial figures, and "turns and tokens:
latest attempt of a resumed step; cost: every attempt" when a row ran more than once (it was
resumed, or carries `earlierCostUsd`). `--csv` prints a header row, then one row per workflow
and step, in the same order, with these columns: `workflow,step,kind,runs,spawns,usage_reported,
retries,gate_rejections,fix_rounds,cost_usd,turns,input_tokens,output_tokens,cache_read_tokens,
cache_write_tokens`. Numbers are plain, and costs are rounded to the micro-dollar. Step ids
and workflow names are free text, so a text cell starting with `=`, `+`, `-`, `@`, a tab or a
CR, after any leading spaces, which a spreadsheet would run as a formula, gets a leading `'`
and is quoted. Numeric columns are never prefixed. `usage_reported` counts the executions of
the rows that reported any usage: a resumed row's two executions both count, though its
turns and tokens are its latest attempt's, so compare it with `spawns` as an upper bound.

What `run.json` does not hold, the report cannot count. A top-level `on_findings: loop`
retry and a resume reuse their row, so the report counts one retry for a resumed row however
many resumes there were, and none for a findings retry (its cost still counts, through
`earlierCostUsd`). A gate answered more than once on the same row keeps only its last answer,
and a resume clears a declined gate's row before it is asked again.

## Disabling a step

`enabled: false` parks a step without deleting it or its prompt. Absent means enabled —
there is no schema default, because a default would serialise `enabled: true` onto every
step in every file on first save.

- **A disabled step never starts**: no session, no artifact, no tokens spent. It is still
  recorded in the run's manifest with a distinct `disabled` status (not `skipped`, which
  means *done*), so a reader can see it existed and did not run.
- **Disabling a loop disables its whole body.** Nothing inside it runs; the body steps keep
  whatever `enabled` value they already had, so re-enabling the loop restores exactly the
  arrangement it was left in.
- **A loop's `until` step can never be disabled** — not while the loop is enabled, not while
  the loop itself is disabled. This is unconditional, which is what keeps "disable the loop,
  disable its `until` step, re-enable the loop" from producing a loop with no exit check.
- **References to a disabled step are dropped, not left dangling.** A step whose `inputs:`
  names a disabled id runs without that input rather than crashing; static validation (id
  uniqueness, reference direction, loop wiring) still evaluates the workflow as declared,
  ignoring `enabled` entirely, so toggling a step can never make a valid file invalid.
  `command` steps are the one exception on the reading side: their `inputs:` is a runtime
  no-op, so a disabled id never needs to be dropped from one.
- **A workflow with no enabled steps fails at run start**, from both `whiphand run` and the
  desktop app, before a run directory is even created.
- **A hand-authored file can still disable a loop's `until` step directly** (bypassing the
  editor's guard). The runner catches this at run start too — a loop whose `until` step is
  disabled can never end, so the run fails immediately rather than burning its iteration
  budget first.

## Human steps

`manual` and `approval` steps stop the run and ask. Core never touches a terminal, so —
exactly as with an interactive session — it builds the question and hands it to the
frontend through `Frontend.runManual`:

- the **CLI** renders it on stderr (so `--json` stdout stays pure NDJSON) and reads the
  answer from the tty. Without a tty it **fails, naming the step**: `whiphand run --yes` is the
  explicit opt-in to taking the step's `default` instead, and it says out loud when it did.
  A gate with `default: ask` is the exception: `--yes` never answers it. On a tty it is asked
  as usual; without one the run fails naming the step (resumable), so a human answers it on
  resume.
- the **desktop** opens a **review screen** over the run page and answers it with the
  `resolveManual` RPC. Its "Approve gates automatically" switch is the agent's `--yes`: it
  takes each gate's default without parking, except a `default: ask` gate (the request
  carries `alwaysAsk: true`), which parks and waits like any gate. A cancelled run tears down the parked question rather than leaving
  the job waiting on a human who will never come.

A workflow containing manual steps run by a frontend that cannot ask fails at **validation
time**, before anything spawns — the same rule every other capability mismatch follows.

`capture: note` asks for free text and writes it as the step's artifact, so a later step can
read it. `show_diff: true` puts the working tree's diff in front of whoever is deciding.

That diff is the run's execution tree (its worktree, when it has one; see *Worktrees*) **against its `HEAD`**, so a workflow that gates on one has to tell
its implementing agent to leave the work uncommitted — an agent that commits as it goes leaves
a clean tree and a human approving a blank screen. Nothing in the engine enforces it: a commit
*removes* porcelain lines rather than adding them, so the write-guard's snapshot cannot see one
either. Every shipped template says it in its `execute` prompt, and `scaffold.rs` pins that (`executing_templates_keep_their_pins`).

### Recording what was approved (`attest:`)

`attest:` on a `manual` or `approval` step lists files, each a templated path (relative paths
resolve against the execution tree), whose content the human's answer stands for. When the
gate is answered *continue*, the engine reads each file and records its path (absolute, forward
slashes) and SHA-256 on the step's row in `run.json`: `attested: [{ path, sha256 }]`. The
`step:manual-resolved` event carries the same list. *Retry* and *abort* record nothing, and a
row that starts again (a later loop iteration, a resume re-running the gate) starts without
one. A file that cannot be read when the gate is answered fails the step, naming it: an
approval of nothing must not read as an approval of something. The `step:manual-resolved`
event still records the human's choice, with an `error` saying why it was not recorded as an
approval, and no `attested`. `validate` checks the paths'
placeholders like any templated field.

The point is that the record lives in engine-owned state rather than beside the files: a
later check compares the file as it is now with what was approved (`whiphand check-stage
--approved-by`, under *Stages*), so rewriting the file, even consistently with its
neighbours, fails.

### Sending work back (`capture: review`)

A `manual`/`approval` step's `capture` field is `'note' | 'review'`, built into a
`CaptureSpec` (`{ kind, label, requiredFor, perFile }`) that core hands the frontend —
`requiredFor` names the choices that cannot be answered without text, because that is
per-choice, not a single boolean: a note you must type to `continue` and a comment you must
type to `retry` are opposite rules. `capture: 'note'` maps to `requiredFor: ['continue']`.

`capture: 'review'` is `requiredFor: ['retry']` and `perFile: true`: the frontend offers one
overall comment plus a comment per file in the diff, and `retry` cannot be answered without
at least one of them. `retry` is only offered inside a `kind: loop`, so this is only useful
there — put the step's own id at the loop's `until:` and add it to the loop's `execute`
step's `inputs:` (dropped by `scopeInputs` on the first iteration, same as any forward
reference) so the next attempt reads what was asked for. Approving still `continue`s the run
past the step exactly as `capture: note` always has; retrying writes the same artifact and
sends a failing verdict round the loop, the same as any other `until` step.

The answer's `comments: FileComment[]` (`{ path, body }`) rides alongside `note` on
`ManualResponse`; a manual step's own artifact renders them as one markdown section per file,
backticked so a path can never parse as markdown, with the choice in the subtitle
(`_approval step 'sign-off' — changes requested_` vs `— approved`) — the agent reading this on
the next iteration needs to know whether it was sent back or waved through with notes,
which `capture: note`'s artifact never said. Blank comments are dropped before writing.

Two non-fatal diagnostics (`validateWorkflowWarnings`, alongside but separate from
`validateWorkflowSemantics`'s fatal problems) catch a `capture: review` step that still runs
but only uselessly: outside a loop, where `retry` is never offered and it degrades to
approve-with-notes; and without `show_diff: true`, where there are no files to comment on
and it degrades to an overall comment only. `whiphand run` prints them to stderr with the
same `⚠` prefix a resumed run's own warnings use.

**The pattern `iterate` uses** (and `research`, under its own step names). An outer loop,
`until: sign-off`, wraps the inner implement/review cycle and the sign-off step itself:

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
        - id: check-fix         # repeats until the checks pass, before 'review' ever runs
          kind: loop
          until: checks
          steps:
            - id: execute
              inputs: [plan, checks, review, sign-off]  # sign-off: the previous ROUND's feedback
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

`execute` sits one loop deeper than `review` — inside `check-fix`, which `fix-cycle` wraps — so
it reads three forward references, one per enclosing loop: `checks` (its own loop, `check-fix`),
`review` (one loop out, `fix-cycle`) and `sign-off` (two loops out, `human-review`). Each is
dropped exactly when *that* reference's own loop is on its first iteration, whether or not an
outer loop has gone round before — see "Nested loops" above. `review` reads `sign-off` the same
way, one loop out from its own `fix-cycle`. Requesting changes sends `fix-cycle` round again
with that feedback attached to both `execute` and `review`; `review` reading it too is
what makes the FAIL-unless-addressed instruction more than a suggestion — an attempt that
ignored the human's request fails the inner loop's own exit check, not just the outer one's.
Only the newest round's feedback carries forward: round 3 sees round 2's, not round 1's,
though round 1's stays on disk under its own round directory (see "Nested loops" above).
`human-review` can itself run out of rounds after enough `retry`s, the same as any other
loop — it stays resumable, and a resume grants one more round by default.

**What each `iterate` step gets** (the shipped template; `whiphand new-workflow` scaffolds from it).
The workflow sets `plugins: { allow: [] }` and `mcp: { allow: [] }`, so no headless step loads
a plugin or an MCP server; the interactive `plan` sets both to `{ deny: [] }`, which restricts
nothing, and leaves `tools:` and `effort:` unset, so the human plans with their own setup.

| Step | Model, effort | `tools:` | `context:` |
|---|---|---|---|
| `plan` (interactive) | opus, unset | runner default | none |
| `execute` | sonnet, `medium` | `read, search, edit, shell` | `{ inputs: inline, tests: tail }` |
| `checks` (command) | — | — | — |
| `review` | opus, `high` | `read, search, shell` | `{ inputs: inline, diff: true, tests: tail }` |
| `commit-message` | haiku, `low` | `read, search, shell` | `{ inputs: inline, diff: true }` |

`checks` replaces the plain test step and runs, for no tokens, `"{{ run.whiphand }}" check-stage
--report "$WHIPHAND_ARTIFACT_EXECUTE"`, which has no stage file here, so it checks only that the
diff is not empty and that the report's `## Changed` matches it (scope and Verify need a stage
file), then the `test_command` and the optional `lint_command` (each skipped when blank).
check-stage runs first, so files the tests or lint write (coverage, `--fix`) are not held against
the report, and its output is printed last, so its summary is in the log's tail. Every part
runs, the failed ones are listed, and the log ends `VERDICT: PASS|FAIL`. `execute` and `review`
both take the log as `tests: tail`: a noisy suite cannot push the verdict out of a 32 KB cap. The executor therefore lists in
`## Changed` every changed path outside `.whiphand` (as `git -c core.quotePath=false status
--porcelain --untracked-files=all` shows them, a path with spaces in backticks), those the
`baseline` step recorded included.
The reviewer stays an independent session: it gets the plan, the report, the checks log, the
baseline and the diff in its prompt, not the executor's reasoning, and its prompt keeps only the
judgement (each requirement met, the code correct, the report's claims true, scope); it may still
run read-only commands such as the plan's `## Verify`.

**What each `develop` step gets.** The same lean defaults (`plugins:`/`mcp:` `{ allow: [] }`, the
interactive `plan` opting back in with `{ deny: [] }`), with the stage file as the plan, so the
checks can also hold each stage to its `## Files` and its approved `## Verify` commands:

```
planning (loop, until approve-verify, 5 rounds)
  plan-check (loop, until collect-verify, 3 rounds)
    plan            interactive; writes the stage files to {{ run.dir }}/plans/
    collect-verify  check-stage --collect: verify.md and verify.lock, or the sections it cannot parse
  approve-verify    approval, default: ask, attest: [verify.md, verify.lock], capture: review
build (stages, one per plans/*.md)
  do-review (loop, until review)
    check-fix (loop, until checks)
      execute       sonnet, medium; read, search, edit, shell; { inputs: inline, tests: tail }
      checks        check-stage --approved-by approve-verify --require-stage, tests, lint
    review          opus, high; read, search, shell; { inputs: inline, diff: true, tests: tail }
  accept            approval, default: continue
  stage-changes     git add
  commit-message    command: the stage's title and ## Goal
  commit            git commit -F
push
```

- **The Verify gate.** The planner's prompt spells out the strict `## Files` and `## Verify`
  formats (see *Deterministic stage checks*) and has it run `check-stage --collect` itself before
  it ends. `collect-verify` runs it again as a `verdict: true` command; a stage file it cannot
  parse fails it, and `plan` opens again with the log (`collect-verify` is a forward reference
  in `plan-check`). Once it passes, `approve-verify` shows the plan and the log, which holds
  `verify.md`, to the human: the desktop and the TUI open each input of a gate, and the CLI's
  prompt prints a gate input that is a command log (`.log`, up to 32 KB) in full under its
  path list, so the commands themselves are on screen on every frontend. The prompt shows any
  control character or bidi control in what it prints visibly (ESC as `^[`, a bidi override as
  `\u{202e}`) rather than passing it to the terminal. The planner is told
  not to make a Verify command run a script the same stage adds, since that script's content
  would be written after the approval. It is `default: ask`, so neither `--yes` nor the desktop's
  auto-approve answers it: the commands it approves run unattended later. *Continue* records
  the SHA-256 of `verify.md` and `verify.lock` on its row; *retry* reopens `plan` with the
  comments (`approve-verify` is a forward reference in `planning`), and the new round's
  `--collect` rewrites both files, so only the latest approval counts.
- **The checks.** Each stage's `checks` is iterate's script with `check-stage --approved-by
  approve-verify --require-stage --report "$WHIPHAND_ARTIFACT_EXECUTE"`: on top of the diff and
  `## Changed` checks, a change outside the stage's `## Files` fails unless the report names it
  under `## Deviations from the plan`, `verify.lock` must be what the gate attested and the
  stage file what the lock hashed, and the stage's frozen Verify commands run. The executor's
  prompt therefore asks for the exact `## Changed` list (both sides of a rename) and an
  explained deviation for any path outside `## Files`; the reviewer's keeps the judgement:
  each acceptance criterion, the code, the report's claims, and whether an `[explained]`
  deviation's reason holds.
- **The commit message is a command, not a model.** `commit-message` writes the stage's
  `# title` (`{{ stage.title }}`, cut at the last space within 72 bytes, or else at 72 bytes
  backed off to a UTF-8 character boundary) as the subject and its `## Goal` section,
  paragraphs and list items re-wrapped at 72 and fenced blocks kept line for line (a `#` line
  inside one is not a heading), as the body, to
  `{{ run.dir }}/commit-messages/<stage id>.txt` (a command's own `output` is a log with a
  header, so it cannot be the message), and prints it. The planner's template says the title
  is the commit subject. `commit` passes that file to `git commit --cleanup=whitespace -F`, so
  a `#` line in a fenced block is kept whatever `commit.cleanup` says. It is plain `awk` under
  `LC_ALL=C`, so mawk, busybox, gawk and Git for Windows' awk all count bytes alike.

**What `factory` adds to `develop`.** `factory` is `develop` taken to a green pull request on
GitHub, and needs the `gh` CLI, logged in, and an `origin` remote there (its `description` says
so; `whiphand doctor` reports `gh` and its login). Planning, the Verify gate and each stage's
`execute`, `checks` and `review` are `develop`'s; the planner is told that the run may go on
unattended after the gate, and that `plan.md` becomes the issue and opens the pull request. The
planner opens `plan.md` with a `#` title, which the issue and the pull request take.

```
planning                  as develop (approve-verify: default: ask)
issue          command: opens one GitHub issue (or links the `issue` input), records the start commit and the title
build (stages)
  do-review               as develop
  guard        command: fails the run unless the review's first line is VERDICT: PASS
  accept       approval, default: continue
  stage-changes, commit-message (develop's + `Refs: #<issue>`), commit
push           git push -u origin HEAD
pr-body        command: plan summary, stage titles and goals, commits, Closes #<issue>
pr             gh pr create, or gh pr edit (title and body) on the branch's open pull request
ci-loop (loop, until ci, 4 rounds)
  ci-fix       sonnet, medium; read, search, edit, shell; inputs [ci]; { inputs: inline, tests: tail }
  ci-push      commit (subject: the report's first line) and push, when ci-fix changed anything
  ci           gh pr checks until none is pending; only pass/skipping passes; verdict: true
```

- **Unattended between the Verify gate and the pull request.** `accept` is `default: continue`,
  so `--yes` takes every stage. A review loop that runs out still reaches that gate (see
  *Stages*), so `guard` stands before it and fails the run when the stage's review did not
  pass; a resume starts the stage's attempt again. The run's state lives in the run folder:
  `issue-number`, `title.txt` (the plan's first `# ` heading, before its first `##` and outside
  code fences, or the feature's first line when the plan has none, cut at 120 bytes on a UTF-8
  boundary) and `start-commit` (HEAD after planning, which cannot move it). The issue body leaves
  out the plan's `#` title, as the pull request body does. A resumed run reuses the issue, and
  `pr` sets the open pull request's title and body with `gh pr edit` rather than opening another.
- **No model writes the pull request.** `pr-body` writes `{{ run.dir }}/pr-body.md`: what
  `plan.md` says before its first `##` heading (its `#` title left out), each stage as a
  checked item with its `## Goal` indented under it (a stage with no `#` title shows its id),
  `git log --reverse --format='- %s' <start-commit>..HEAD`, and `Closes #<issue>`. It is
  `awk` under `LC_ALL=C`, like the commit message, and the stage files are read in byte
  order, the order the build took them.
- **CI.** `ci` sleeps a minute so a fresh push registers its checks, then reads every check's
  bucket with `gh pr checks --json bucket,name,link` every 30 seconds while any is `pending`,
  up to `ci_timeout_minutes` (checked to be a whole number by `issue`, before any stage is
  built; the step's `timeout_ms` caps it at four hours). It passes only when every check is
  `pass` or `skipping`: a `fail` or a `cancel` (a job that hit its `timeout-minutes` ends
  cancelled) fails, whatever gh's exit code. The log then holds the last 30 lines of each such
  GitHub Actions job (`gh run view --job <id> --log-failed`), and the checks, and `ci-fix` gets
  its tail in its prompt (200 lines, so several jobs fit). A gh error three polls in a row
  fails the round.
- **No checks is not a pass.** A broken workflow file, a `paths:` filter, a push-only
  workflow, a first-time contributor's approval or a slow GitHub all report no checks, and an
  unreviewed `ci-fix` could make a failing job disappear. So when no check appears within five
  minutes `ci` fails, saying so, unless the `allow_no_checks` input is `yes` (for a repository
  without CI); and it fails regardless when the branch changed anything under
  `.github/workflows` since `start-commit`. `ci-fix` is told to change nothing for such a log,
  so the loop runs out and the run stops, resumable, for a human.
  `ci-push` refuses to commit a `ci-fix` change under `.github`, and stops the run for a human:
  a fix that edits the CI configuration could make a failing check pass by dropping it.
- **Round 1.** The wait closes the loop's body, since a failing `until` skips the steps after
  it; so round 1's `ci-fix` runs with no log, reports "Nothing to fix" and changes nothing.
  Skipping that spawn would need a conditional step, which the engine does not have. There is
  no background job or `kill`: the poll loop and the deadline are plain `sh`, so Git for
  Windows' `sh` runs them as dash does.
- **The guard** reads the review's first line as the engine's `parse_verdict` does
  (`grep -Eiq '^verdict:[[:space:]]*pass([^[:alnum:]_]|$)'`), and `issue` refuses a run, before
  it reuses or links an issue, only when neither the plan's `#` heading nor the feature's first
  line gives a title, since the pull request takes the same title once every stage is built.

### The research workflow

`whiphand init` also ships `research`, which answers a question instead of building anything, so
it has no branch, no `test_command` and no commit. It is the same two-loop pattern with a report
where the diff would be:

```yaml
- id: frame                # interactive, read-only: settle the brief with the human
  output: brief.md
- id: human-review
  kind: loop
  until: read
  steps:
    - id: investigate
      kind: loop
      until: check
      max_iterations: 3
      steps:
        - id: research     # headless, read-only: writes report.md
          inputs: [frame, check, read]
        - id: check        # headless, read-only, verdict: true
          inputs: [frame, research, read]
    - id: read             # approval, capture: review, shows the report
      verdict: true
      inputs: [research]
```

`frame` opens by asking for files or docs to read first, then settles the precise question, what
is in and out of scope, which sources count, and what the answer must contain. Its artifact is
`brief.md`. `research` writes `report.md` with four sections — `## Answer`, `## Evidence` (each
claim tied to a `file:line` or a URL), `## Confidence and gaps` and `## Open questions` — and may
make no claim without a source. Web access is whatever tools the runner gives the step; the
prompt only says to use them if there are any. `check` fails the report when it does not answer
the brief's questions, when a claim has no source, or when a source it spot-checks does not say
what the report claims, and sends `research` round again with its findings. `read` shows the
report; approving ends the run, and requesting changes sends `investigate` round again with the
comment attached to both `research` and `check`.

`read` has no `show_diff`, since nothing in the working tree changes, so `capture: review` takes
an overall comment and no per-file ones, and `validateWorkflowWarnings` says so. That is the
intended shape here, not a mistake to fix.

### The desktop's review screen

The run is *blocked* at this point, so the decision gets the whole page rather than a card
competing with the header, the stepper and the tabs. The screen takes a left rail of things
to review and one large pane to read them in, with the choices pinned along the bottom:

- **Changes** — the working tree file by file, side by side, when the step set `show_diff`.
  Fed by the `getWorkingDiff` RPC over `workingDiffFiles` (`engine/diff.ts`), *not* by the
  `context.diff` string the CLI prints: that one is capped at 400 lines and omits untracked
  files entirely, so a file the run just created never reached the person approving it.
- **Each declared input** — `inputs: [review, plan]` becomes one rail entry per artifact,
  rendered full height by the same viewer the Artifacts tab uses. This is what makes signing
  off a plan need no new machinery: a step with `inputs: [plan]` and no `show_diff` is
  already a plan-review screen.

Under `capture: 'review'`, a footer below the diff pane offers a comment on whichever file is
open — collapsed to a one-line toggle by default (the header comment is explicit that
vertical space belongs to the change set, so a permanently-parked textarea would spend the
wrong budget), auto-expanded for a file that already has one. `DiffFileList` dots the rail row
for every path with a draft, which is the only way to see what you have already said without
clicking through every file. The decision bar's textarea is relabelled from `capture.label`
("Feedback" rather than "Note") and its disabled rule reads `capture.requiredFor.includes`
the choice being clicked, rather than a hardcoded `continue`; next to the button that sends a
`retry`, a plain count — *3 file comments* — since that click is consequential and the
comments themselves are off-screen at the moment it is made. `retry` itself reads **"Request
changes"** under this capture kind (`CHOICE_LABEL` in `from-manual.ts` becomes a function of
the capture kind): "Retry" describes what the loop does, "Request changes" describes what the
human does, and this screen belongs to the human.

`ReviewOverlay` is kept mounted, hidden with `display: none`, while the human backs out to the
`PendingDecisionBar` — the same pattern the run page's own tabs use, and for the same reason:
unmounting would throw away a typed note or a dozen per-file comments, exactly as it would
throw away the terminal's xterm buffer.

It is rendered *instead of* the page body, not floating over it — one Fluent Modalizer at a
time is a hard rule here (see the run page's own dialogs), and a full-bleed dialog would
also stack with the artifact viewer's save-conflict dialog inside it. Backing out leaves a
bar saying the run is still waiting, because a blocking question must never be reachable
only from behind a tab; Escape deliberately does nothing.

`workingDiffFiles` reads the tree through a **throwaway index** (`GIT_INDEX_FILE` at a temp
path, `read-tree` then `add -A`), which is what lets one pass cover tracked edits, renames,
binaries and untracked files alike without touching the real index.

## Active time versus wall clock

A run's or step's wall-clock span (`startedAt` → `endedAt`, or now) includes every moment it
sat waiting on a person. The journal therefore records waits as they happen, so readers can
report **active time** instead. Two optional fields, on step rows (including `loop` and
`stages` rows) and on the run manifest:

- `waitedMs` — total milliseconds of closed waits.
- `waitingSince` — ISO timestamp of the wait open now; absent when not waiting.

Both are written **only once a wait happens** (and `waitedMs` only once it is above 0), so a
run that never waited has today's manifest shape and older manifests stay valid unchanged.

A wait opens and closes on the run and on every row with `status: running` (the current step
plus its enclosing loop/stages rows; steps run one at a time):

- `session:await` with `awaiting: true` opens a wait, whatever the `reason` (`turn`,
  `permission`, `away`, `attention`). While one is open, another `awaiting: true` (even with a
  different reason) leaves it open and does not move `waitingSince`; `awaiting: false` closes it.
- `step:manual` opens a wait and `step:manual-resolved` closes it.
- `step:done`, `step:verdict`, `loop:done`, `stages:done`, `run:done`, `run:error`,
  `run:cancelled`, and the path that marks leftover rows failed or interrupted close any open
  wait at the same instant they stamp as `endedAt`.

Closing adds `now − waitingSince` to `waitedMs` and removes `waitingSince`. Time a run spent
stopped counts as waiting too: on resume, the gap between the previous end (`endedAt`, else
`heartbeatAt`, else `updatedAt`) and the resume is added to the run's `waitedMs` (rows the
resume resets to pending drop their wait fields with their timestamps). Repairing an abandoned
run closes any open wait at the end time it assigns.

Time the host spent asleep counts as waiting too. The heartbeat remembers when it last
ticked; a tick more than three intervals after the previous one means the process was frozen,
and `gap − heartbeat_interval` is added to `waitedMs` on the run and on every `running` row.
An object with a wait already open gets nothing (that wait covers the gap), and neither does
a tick that finds the lease lost.

`active_ms(row, end)` in `whiphand-core` (`active_time.rs`) turns a row into its active time:
`(end − startedAt) − waitedMs − (end − waitingSince, if open)`, floored at 0, and `None`
without a usable `startedAt`. A row without the fields gives the plain wall-clock span.

## Run names

A run is minted as `YYYYMMDD-HHmmss-xxxx` and that id never changes: `listRuns` sorts by
it, retention prunes oldest-first by it, and it is a path segment. On top of that a run
carries an optional **name** — a human label shown in the runs grid, the run page and OS
notifications, in place of the raw id:

```bash
whiphand run feature --input feature="oauth support" --name "OAuth support"
whiphand rename-run 20260907-141233-a3f1 "Something better"   # '' clears it
```

The name lives in a `.name` marker file beside `run.json`, not in the manifest — the same
reason the lock marker is a file. `RunJournal` holds the manifest in memory and rewrites it
on every event, so renaming a *running* run through `run.json` would be clobbered by the
next event; a marker file is atomic, needs no manifest version bump, and survives copying
the run directory. `listRuns`/`getRun` overlay it onto every summary exactly as they
overlay `locked`.

Names are labels, not identifiers: they need not be unique, and `--resume` still takes the
id.

### The name as a variable

A run's identity reaches its steps two ways, because prose and shell lines have different
hazards:

| | prompts, manual titles/instructions, `run:`, `cwd:` | a `command` step's shell |
|---|---|---|
| the name | `{{ run.name }}` | `$WHIPHAND_RUN_NAME` (unset when unnamed) |
| the slug | `{{ run.slug }}` | `$WHIPHAND_RUN_SLUG` |
| the id | `{{ run.id }}` | `$WHIPHAND_RUN_ID` |
| the run directory | `{{ run.dir }}` | `$WHIPHAND_RUN_DIR` |
| the execution tree | `{{ run.workdir }}` | `$WHIPHAND_WORKDIR` |

`run.slug` is the name lowercased to `[a-z0-9-]`, capped at 48 characters — the same shape
`WORKFLOW_NAME_RE` validates, which is already git-ref safe. An unnamed run (or one whose
name slugifies to nothing) reads as its id in all six, so a workflow never has to branch on
whether a name exists.

**Prefer the env vars in a shell line.** A name is arbitrary human text, and interpolating
it into a `sh -c` string is a quoting hazard the slug only partly mitigates:

```yaml
  - id: push
    kind: command
    run: git push -u origin "feature/$WHIPHAND_RUN_SLUG"
    output: push.log
```

A workflow that wants its own branch and checkout does not need a `command` step for it: the
`worktree` key makes the engine create one before the first step (see *Worktrees* below), and
`{{ run.slug }}` is what the branch name is usually made of. Per-step worktree isolation stays out
of scope (see below) — there is no git-write layer here.

Both values are **frozen for the life of the process**. A rename mid-run must not change a
slug a step has already put into a branch name, and `{{ run.name }}` must never disagree
with `{{ run.slug }}` inside one run. A resumed run is a new process, so it picks up
whatever the run is called then.

### Naming a run automatically

`runs.auto_name` (off by default) asks the workspace's default runner for a 2-5 word name
when a run is started without one. It happens before the first step — deliberately, since
a name minted at the end could not feed a worktree or a branch — through an optional
`suggestName` adapter method whose reply is captured with the same `SpawnSpec.capture`
plumbing command steps use. Its absence on an adapter *is* the capability check.

The capture is the runner's whole stdout, so the prompt reaches it on stdin wherever the
runner reads one: copilot narrates reading a prompt file ("Reading prompt.txt…", then the
tool's own lines) on stdout, and that narration would become the name. copilot's
`suggestName` therefore takes the prompt on stdin with `-s` and no tools at all.

It is best-effort in every direction: a runner that cannot answer, a failed spawn, a
20-second timeout, or a reply with nothing usable in it all leave the run unnamed. It never
fails or meaningfully delays a run, and a dry run skips it entirely.

## Worktrees

A run can execute in its own git worktree on its own new branch, so two runs of the same workflow
proceed side by side without sharing a checkout. It is a property of the *run*, decided before
step one.

```yaml
worktree:                          # or `worktree: true`, or `worktree: false`
  base: "{{ inputs.base }}"        # a git revision; default HEAD
  branch: "feature/{{ run.slug }}" # the new branch; default whiphand/{{ run.slug }}
  sync: true                       # start from the base's fetched upstream; default true
```

`worktree: true` is the same as a mapping with both defaults. `base` and `branch` are templates
over `inputs.*` and `run.*`, rendered after auto-naming, so the branch can carry the run's slug.
The shipped `develop` workflow declares it, with a `feature/…` branch. `iterate` does not: it
works on whatever branch the workspace is on and never switches or creates one.

**Per run override.** `whiphand run --worktree` turns it on for a workflow that does not ask for
one (with the defaults above); `--no-worktree` runs in the workspace even if the workflow asks.
They contradict each other, and neither applies to `--resume`: a resumed run returns to the tree
it started in. The desktop's New Run dialog has the same choice as a switch, defaulting to what
the workflow says.

**Where it lives.** At `<data dir>/wt/<suffix>-<short-slug>`: `<suffix>` is the random tail of the run
id and the slug is the first 16 characters of the run's name (just `<suffix>` for an unnamed run).
Folders are kept short to stay under the Windows path limit. If that folder is taken, the full
`<run-id>-<slug>` is used instead. The recorded `worktree.path` is what resume, remove and the diff
read, so older runs keep their `<workspace>/.whiphand/worktrees/<run-id>[-<slug>]` folder. The
engine writes a `.gitignore` containing `*` in the `wt` folder itself, so in a local workspace the
checkouts never show up as untracked in the main tree, whatever the repository's own ignore rules say.

**Workspace versus execution tree.** The *workspace* is where the run was started: it holds
the data dir, the run folder (`<data dir>/runs/<id>`, so artifacts, `run.json` and the journal),
config and workflows. The *execution tree* is where steps run: their `cwd`, an agent's working
directory, `git diff`. Without a worktree they are the same directory. With one, the execution
tree is the worktree root plus the workspace's own prefix inside its repository, so a workspace in
a repository subdirectory runs in the same subdirectory of the worktree. `{{ run.workdir }}` /
`$WHIPHAND_WORKDIR` is the execution tree; `{{ run.dir }}` stays the run folder in the workspace.

**Refusals and failures.** Problems the engine can see before creating anything are *preflight
refusals* and leave no run behind: the workspace is not a git repository, git cannot be run,
`base` is not a commit (or the repository has no commits). Problems found while creating the
worktree are *creation failures*, and the run fails with the reason: the branch name is not a
valid ref, the branch already exists, or `git worktree add` itself fails.

**Resume.** A resumed run reuses the worktree it recorded, provided the directory still exists and
is still on the recorded branch. If not, resume is refused with the path and the reason; it never
falls back to the workspace, since that would run the remaining steps against the wrong tree.
Resume is also refused while another `running` run uses the same worktree path: two runs must not
edit one checkout at once.

**Continuing in a run's worktree.** A new run, of any workflow, can execute in the worktree an
earlier run created (`continue_in`: the source run's id). It is not a resume: the run is fresh, with
its own id, folder and steps, and only its execution tree is the source's recorded worktree. This
serves "a few more changes after a workflow finished" and "the PR needs fixes" without a new branch
or checkout. Nothing is created, fetched or branched, and the workflow's own `worktree:` key is
ignored. The new run's `run.json` `worktree` is a copy of the source's record plus
`continuedFrom: <source run id>`, and `run:start` carries it. These are *refusals* that leave no run
behind: `continue_in` together with a per-run worktree override or with resume; a source run that
does not exist or has no worktree; a worktree whose directory is gone or is no longer on the
recorded branch (start a fresh run; it is not recreated); and a worktree that another `running` run
is using, which the refusal names. Runs that share a worktree are independent; what deleting one
does to the checkout the others use is decided separately.

**The run folder from inside the worktree.** The run folder is outside the execution tree, so an
agent that must read and write artifacts there is given access to it: claude and copilot get
`--add-dir=<run dir>`, and the flag is present only when the run folder is outside the tree.

**The diff.** `getWorkingDiff` is run-scoped: it takes the run id and diffs that run's execution
tree against its `HEAD`, so a review screen shows the run's own changes whatever else is going on
in the main checkout.

**Cleanup.** Deleting a run, and retention pruning, remove the run's worktree first. A worktree can be
shared by several runs (a new run may continue in an earlier one's): it is removed only with the last
run that records it, so deleting or pruning any other run removes just that run's folder. A worktree
with modified or untracked files is *dirty*: delete of the last run refuses (`worktree-dirty`) and
keeps the run unless the request carries `force`, which the desktop app and TUI send after the user confirms
discarding the changes (`git worktree remove --force`; `locked` and `running` still refuse), and pruning skips the runs of that worktree and records one reason. A worktree already gone from disk is not an error; git's
record of it is pruned. `whiphand worktree remove <run-id>` removes one by hand, keeping the run
(and naming any other runs that shared it, which can no longer be resumed),
and `--force` discards a dirty tree's changes. **Branches are never deleted** by any of this:
the work on them is yours to merge or drop.

**Syncing the base.** By default the engine starts the branch from the base's upstream, not from
whatever the local base happens to be:

```yaml
worktree:
  base: main
  sync: true      # the default; `sync: false` starts from the local base and never fetches
```

With `sync` on, the start commit is chosen like this:

1. If `base` is not a local branch with an upstream (`HEAD`, a SHA, a tag, a branch that exists
   only locally), the branch starts from the local `base`. Nothing is fetched and nothing is
   reported.
2. Otherwise the engine runs `git fetch <remote> <branch>`. If that fails (offline, no
   credentials; a credential prompt fails rather than hanging), the branch starts from the local
   `base`.
3. After a fetch, if the local `base` is an ancestor of the remote-tracking ref (it is behind or
   level), the branch starts from the remote-tracking commit. If the local `base` has commits the
   remote lacks, it starts from the local `base`.

Each fallback in 2 and 3 is reported as `run:degraded` with capability `worktree-sync` and git's
reason, so it appears in the run log and the journal. A fallback never fails the run. `run.json`
records the commit actually used as `worktree.baseSha`, and what it started from as
`worktree.startedFrom`: `origin/main` when synced, the base as written (`main`, `HEAD`) when not.
Runs recorded before `startedFrom` existed resume and are removed as before. Preflight is
unchanged: `base` must still resolve locally.

**Why the base branch is never checked out.** The engine only reads the remote-tracking ref and
never checks out, fast-forwards or otherwise moves the local base, in the worktree or anywhere
else. Git refuses to check a branch out in two worktrees at once, so a flow that ran
`git checkout main && git pull` inside the worktree left `main` taken there, and `git checkout
main` then failed in the main tree and in the next run's worktree. Starting the new branch from a
commit leaves the local `main` where it was, so concurrent runs and the main checkout never
collide. The cost is that local `main` is not updated by a run; the remote-tracking ref is.

Templates written for the older flow, which fetched inside the worktree with a `sync-base` step
(`git fetch origin "{{ inputs.base }}" && git reset --hard FETCH_HEAD`), still work and are
redundant. `whiphand init` writes templates to new workspaces only; an existing workspace keeps its
copies until you replace them.

## Storage and scopes

**The user root.** Per-user state lives in `~/.whiphand` on every platform; `WHIPHAND_CONFIG_HOME`
overrides it. On first run (when the override is not set) the global `config.yaml` and
`workflows/*.yaml` are copied once from the legacy per-platform config folder
(`~/.config/whiphand`, `~/Library/Application Support/whiphand`, `%APPDATA%\whiphand`). Nothing is
overwritten and the legacy files stay.

**The workspace key** is `<basename>-<hash6>`: the folder's lowercased, filesystem-safe basename
(at most 24 characters) and six hex digits of a hash of its canonical path. The workspace's user
folder is `<user root>/<key>`.

**Storage modes.** A workspace's *data dir* holds its runs (`runs/`), worktrees (`wt/`) and
workspace `config.yaml`.

- **Local** (the default, and every workspace that existed before): the data dir is
  `<workspace>/.whiphand`.
- **User**: the data dir is the user folder `<user root>/<key>`, which holds a `workspace.yaml`
  marker with the workspace's `path:`. A workspace is in user storage only when that marker names
  this very path; a missing, unreadable or mismatched marker (a key collision) means local.

An explicit `artifacts_dir` in the config still decides where runs go.

**Workflow scopes and priority.** Three scopes, searched in this order for a bare name:

1. **project**: `<workspace>/.whiphand/workflows/`, committed with the repository to share with a team.
2. **workspace**: `<user root>/<key>/workflows/`, private to this workspace and outside the repository.
3. **global**: `<user root>/workflows/`, reused by every workspace.

The first match wins and same-named workflows in later scopes are shadowed (listed as such).
`project:<name>`, `workspace:<name>` and `global:<name>` select a scope explicitly; a path to a YAML
file bypasses lookup. `whiphand new-workflow` writes to project by default, `--workspace` to the
workspace scope and `--global` to global.

**`init` choices.** `whiphand init --storage <local|user> --workflows <local|global>` (asked on a
terminal when omitted; the TUI and desktop app ask too). `--storage user` writes the marker.
`--workflows local` copies the starter workflows into this workspace's project scope;
`--workflows global` adds only the missing ones to the global folder. For example,
`whiphand init --storage user --workflows global` keeps the data in the user folder and the starter workflows global.

## Workspace configuration

Config layers, later over earlier: built-in defaults, the **global** `<user root>/config.yaml`,
the **workspace** `config.yaml` in the data dir (read only in user storage; in local storage it is
the project file below), then the **project** `<workspace>/.whiphand/config.yaml`. `whiphand config
set` writes the workspace layer, or the global one with `--global`. Settings are kept separate from
portable workflows so a workflow can be shared across workspaces with different policies:

```yaml
defaults:
  runner: claude
on_findings: report        # report | loop | interactive
loop:
  max_iterations: 3
artifacts_dir: .whiphand/runs   # default: <data dir>/runs
runs:
  max_retained: null
  auto_name: false
  max_attachment_mb: 25    # per-file cap on --attach / the New Run dialog's attachments
```

`on_findings` governs what happens when a review step reports problems — deliberately a
per-workspace choice rather than something the tool hardcodes:

- **`report`** (default) — write the findings artifact and end the run. No follow-up
  action is taken automatically; the operator decides what to do next. No risk of runaway
  spend.
- **`loop`** — feed the findings back into the `execute` step for another pass, bounded by
  `max_iterations`. Requires the reviewer to emit a structured pass/fail signal `whiphand` can
  act on, not just prose. Predates `kind: loop` and is inferred rather than declared (it
  rewinds to the nearest earlier `writes: true` step); prefer an explicit loop, which says
  in the workflow what this only implies.
- **`interactive`** — hand the operator a live session with the findings preloaded, using
  the same mint-then-resume-harvest mechanism as the plan step.

A workflow may set its own `on_findings`, overriding the workspace default for that workflow
specifically.

## Desktop app architecture

Three principles hold the desktop shell to the same guarantees as the CLI:

1. **The workspace stays the source of truth.** Everything authoritative already lives in
   the workspace's data (`config.yaml`, `workflows/`, `runs/<id>/run.json` in its data dir, plus
   `events.ndjson`). The desktop's own app-state store holds only *convenience* data —
   pointers, preferences, history. Deleting it must lose zero work and break nothing.
2. **The agent owns all disk I/O.** App-state persistence goes through the agent's RPCs
   (`crates/whiphand-agent`),
   same as `readArtifact`. The webview gets no fs capability of its own beyond the Files
   tab's explicitly-granted scope (see the desktop webview security notes in
   `docs/review-backlog.md` if present, or `apps/desktop/src-tauri/src/lib.rs`).
3. **CLI/UI parity holds.** `whiphand-core` is never given a UI-only code path, and no
   desktop feature does something the CLI cannot — see `parity/`.

**Workspace-scoped navigation.** The sidebar is organized by scope, since mixing the two
was the actual confusion:

- **Top** — the workspace switcher: colour square, name, path. Pinned workspaces sort first;
  Ctrl/Cmd+K opens a filter-as-you-type switcher. The colour is one of the PlainBytes
  `cat-1` to `cat-8` identity colours, picked by an FNV-1a hash of the absolute path, so
  two workspaces named the same are still tellable apart.
- **Upper block** — pages that act on the open workspace: Runs, Workflows, Files, Settings.
  Disabled, not hidden, when no workspace is open.
- **Lower block** — pages that outlive any workspace: Activity, Doctor, Preferences. These
  work with no workspace open.

`nav.ts`'s `requiresWorkspace` column is the single source for which pages are gated.
Switching workspace clears the previous one's cached runs, workflows and config rather than
leaving them on screen until each page refetches, and every job is tagged with the
workspace it started in, so a run in one workspace never drives another's window title, run
rows, or notifications. One workspace is active at a time — there are no workspace tabs and
no second window — but the Activity page, sidebar job badges, and notifications all carry
cross-workspace *awareness*, and pinning plus Ctrl+K make switching cheap enough that
simultaneity is rarely what was actually wanted.

**Desktop notifications.** The desktop shell sends them through its own `notify` command
(`apps/desktop/src-tauri/src/notify.rs`, built on `notify-rust`), not through
`tauri-plugin-notification`: on desktop the plugin discards the handle `notify-rust` returns,
and that handle is the only way to see a click. Each notification carries its job id. A
click raises the main window and emits `notification-clicked` for that job, and `App` routes
it through the same `openRun` path as a click on the sidebar's "Ongoing runs", so the run's
tab opens or is activated, and a run in another workspace switches workspace first. Limits:

- On GNOME Wayland, focus-stealing prevention may show a "ready" prompt instead of raising
  the window, because no xdg-activation token is passed (tracked in `docs/review-backlog.md`).
- On Windows a click only navigates while the app is running.
- The web build's browser notifications do not navigate on click.

**The run's step strip.** The strip above the tabs on the run screen follows five rules, so
that a run with many stages fits on screen and looks the same at any window size:

- **Nothing in it wraps.** A row of step pills scrolls sideways instead, so the layout does
  not depend on window width.
- **The top level stacks into bands.** Consecutive ordinary steps share a band; a `stages`
  step takes a full-width block of its own between bands.
- **Each stage is one collapsible row.** Closed, a stage is a single line carrying its
  rollup; open, it shows its steps. A stage starts open only if it holds the focused step,
  is running, or has failed.
- **The strip is capped and scrolls.** It is limited to a clamp of the frame's height
  (`clamp(140px, 38%, 460px)`), so expanded stages cannot squeeze the tabs panel away. The
  cap is CSS, not a measurement: the page's `<main>` is its only scroller and the run frame
  fills it, so the percentage resolves with no JavaScript. The collapse chevron remains the
  way to hide the strip entirely.
- **The open stage follows the run until the reader touches it.** The first explicit open
  or close latches the following off for that run, and from then on stages neither fold nor
  steal focus as the run moves on. Reopening a run starts following again.

**Moving steps in the workflow editor.** The editor shows the step tree as one flat,
indented list, and a step moves three ways. Move up / Move down swap it with a neighbour in
its own list. Move out of container puts it right after its loop or `stages` step. Move into
container above makes it the last body step of the container just above it. The third way
is to drag the handle at the start of the card's header. The drag uses `@dnd-kit`'s pointer
events rather than native HTML5 drag-and-drop: the Tauri window keeps `dragDropEnabled` on
for attachment file drops, which blocks HTML5 drag events in WebView2. The row under the
pointer picks the gap, and the sideways distance, in indent widths, picks the depth: drag
right to go into the body of the container above, left to leave a body. A line marks the
drop at its projected depth. Touch drags start from a press-and-hold, so a plain swipe
still scrolls. From the keyboard: Space or Enter picks the step up, Up/Down move between
gaps, Left/Right change depth, Space or Enter drops, and Escape cancels. A dragged
container takes its whole body with it. Buttons and drag share one set of rules, and a
refused move leaves the draft untouched. The disabled button's tooltip, or the dashed red
drop line, gives the reason:

- a `stages` step cannot nest: it cannot go into a loop or into another `stages` body;
- a container cannot go into itself or any of its own descendants;
- a loop's `until:` step cannot leave that loop's direct body.

Reference order is not checked when a step moves. A move that leaves an `inputs:` entry
pointing at a later step is still reported at Save by the agent's validator, like any
other broken reference.

### Visual style

The desktop and web app follow the PlainBytes design system, published as
[`@plainbytes/ui`](https://plainbytes.github.io/PlainBytes.Ui/). Its `rules/apps.md` is the
source of truth for how the app looks; this section records only how Whiphand wires it in.

- `index.css` loads the package's fonts, tokens and `pb-*` rules, and `<body>` carries
  `pb pb-app`. The fonts ship in the bundle; nothing is fetched at runtime.
- Fluent stays. `src/lib/pb-theme.ts` builds the light and dark Fluent themes from the tokens
  (brand ramp, surfaces, signals, the radius scale, `shadow-overlay` only on what floats,
  Archivo and JetBrains Mono), so components written against Fluent's tokens pick the style
  up without change. Menus, popovers and dialogs are raised onto `surface-raised` in
  `index.css` by their `fui-*` classes, since Fluent paints them with the pane background.
- Inline styles that set a corner use the radius tokens (`var(--radius-s)` and so on), never
  raw pixels.
- A list beside its detail is one pattern everywhere (the Files page, a run's Artifacts tab,
  the review overlay): `SplitView` frames a sunken side pane and the main pane in one
  hairline border with a draggable divider (`ResizablePane`, width stored per view), and
  each pane starts with a `PaneHeader`. A file's header shows its path relative to the
  workspace or run; the absolute path is only in the tooltip and Copy path. Views of the
  same content (Rendered/Source, Unified/Side by side) are a `SegmentedSwitch` in that
  header. Under 600px the split becomes list then detail, and the detail's header starts
  with "← Files".
- `FileTree` is our own `pb-tree`, not Fluent's tree: one tab stop with the usual tree keys,
  F2 and Delete for the row actions, and Shift+F10 or a right click for the row menu. The
  review's changed-files list uses the same rows.
- Live work shows `PbSpinner`, never Fluent's round `Spinner`: the hexagon for one thing
  running (a step, a run, a busy button, a loading pane), the rhombi for connecting. It
  always has a word beside it or in its accessible name, and a busy button says what it is
  doing ("Deleting", "Saving").
- A status is a square mark and a word (`StatusWord`, `StatusBadge`): filled for an
  outcome, hollow for interrupted, cancelled and pending, the hexagon spinner for running.
  A mark stands alone (`StatusMark`) only on a control whose name or caption already says
  the state, such as a run tab, a sidebar row or a step tile. "Waiting on you" is amber
  and may repeat; never circles, never magenta.
- A kind or flag is a `Tag`, lower case: neutral for kinds and counts, indigo for loop,
  stages and ends loop, and ok, fail or wait only when the tag states an outcome. A
  workspace's colour is an 8px `pb-swatch` beside its name.
- A run's steps are `pb-step` tiles joined by `pb-steps__link` hairlines: mono number,
  status mark, name, and a caption with what the step uses and how long it took. The edge
  says the state (indigo running, amber waiting, red failed); a succeeded step keeps the
  hairline. The current step has `aria-current="step"`, a 2px indigo edge and the indigo
  tint. Loops and stages are hairline frames.
- The shell is the PlainBytes app shell: a `surface-sunken` sidebar with one hairline to
  the main column. The current nav item has `surface-selected` and an indigo icon, with no
  bar beside it. Counts are mono text (`NavCount`), amber behind the waiting mark when a
  run waits on you. A page head sits on the page's own ground with a hairline under it,
  and its meta, such as a run's elapsed time, is mono.
- Tabs are 13px/600, muted until selected; a count is `pb-tab__count`. Tabs are never
  italic: a preview run tab is set in regular weight instead. A run tab's status mark
  follows its label rather than leading it, because the workspace swatch already leads.
- A page head's actions are a `pb-toolbar` of subtle icon buttons named by their
  tooltips, with a `pb-toolbar__sep` hairline before Delete.
- A message about the whole view is a `PbMessageBar`: tint band, square mark, a bold word,
  the sentence, and at most two actions on the right. The word defaults per intent (Note,
  Done, Check, Error) and should be named where the site knows better ("Agent down").
  `DismissibleWarning` is the same bar with a dismiss button.
- Dialogs are 480px with a hairline edge over the `scrim`. Actions run safe first,
  committing last; a destructive dialog focuses its safe action and is the one place a
  filled danger button appears. In a menu the destructive item comes last, after a
  divider, in `signal-fail` (`wh-menu-danger`).
- An empty pane is an `EmptyState`: a 40px `line-strong` glyph, an optional 16px title,
  one sentence and at most one action, centred.
- Code that bakes colours in reads the tokens directly: the terminal (`ansi-*` on
  `surface-sunken`), mermaid diagrams and the workspace `cat-*` colours.
- One deliberate exception: the System, Light and Dark preference stays. The rules say the
  theme follows the system with no toggle; Whiphand keeps the preference and mirrors it to
  `data-theme` on `<html>`, which the token CSS honours.

## Out of scope

DAG or parallel steps, `codex`/`gemini` adapters, per-step git worktree isolation, merging a run's branch back, and
spend ceilings/telemetry (`max_spend_usd` — cycles are bounded by `max_iterations` only).
These are plausible follow-ups, not commitments.

## Releases

Releases are started by hand from GitHub Actions:

1. **Bump the version** in a PR and merge it: `npm run bump -- 0.1.4` writes the version
   everywhere it lives, `package-lock.json` included.
2. **Run the release workflow.** On GitHub, go to **Actions → Release → Run workflow**, keep
   the branch on `main`, enter the version (`0.1.4`), and run it.
3. **Wait for the build** (about 10–15 minutes). `.github/workflows/release.yml` checks that
   the version matches the code, then builds Linux and Windows into a draft release: the CLI
   binaries (`whiphand-linux-x86_64`, static, and `whiphand-windows-x86_64.exe`), the
   `whiphand-cli` .deb, the desktop bundles (which carry the same CLI as a sidecar),
   `latest.json` for Tauri's updater, and a `SHA256SUMS` file.
   It publishes the release as `v0.1.4` only once everything is uploaded, with notes
   generated from the merged PRs. You can edit the title and notes afterwards.

Releases in this repo are **immutable**: once published, their files can't be changed, and a
version can't be released twice, even after deleting the release. A mistake ships as a new
patch version. If the build fails partway, nothing is published and the draft stays hidden:
re-run the failed jobs from the run page, or run the workflow again with the same version,
which reuses the draft.

Once the release is public, the `winget` job opens the PR to
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) that adds the new version of
`PlainBytes.Whiphand` (the Windows CLI, as a portable exe). It is skipped until an operator has
set it up, once:

1. Fork `microsoft/winget-pkgs` under the account that will open the PRs.
2. Submit the first version by hand: `wingetcreate new
   https://github.com/PlainBytes/whip-hand/releases/download/v<version>/whiphand-windows-x86_64.exe`,
   with identifier `PlainBytes.Whiphand`, installer type `portable` and command `whiphand`.
   The job can only add versions to a package that exists.
3. Add a classic token of that account with `public_repo` as the `WINGET_TOKEN` secret.

A winget failure never touches the release, which is already published by then; rerun the job.
The standalone CLI does not update itself: winget, apt or the install scripts do it, while the
copy inside the desktop bundle updates with the app.

Only the `.AppImage` and the Windows NSIS installer self-update. The `.deb` prompts with a
link to the release page instead, since Tauri's updater cannot install into a `.deb`.

### The updater signing key

Set up once for this repo. The steps below are kept for a fork or a change of owner, and
neither can be done by CI:

1. **Generate the key**, on your own machine:

   ```bash
   npx @tauri-apps/cli signer generate -w ~/.tauri/whiphand-updater.key
   ```

   Back the private key up somewhere outside GitHub before going further: Tauri's updater
   only accepts a manifest signed by the key matching the `pubkey` compiled into the
   installed app. If the private key is lost, every copy already out there is permanently
   unable to auto-update — there is no recovery path short of every user reinstalling by
   hand.
2. **Put the key into the repo and the CI secrets.** The *public* key is committed in
   `plugins.updater.pubkey` in `apps/desktop/src-tauri/tauri.conf.json`. The private key
   and its password are repository secrets named `TAURI_SIGNING_PRIVATE_KEY` and
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, which `release.yml` passes to `tauri-action`.
   `node scripts/version.mjs --check-release` confirms the committed key is no longer the
   `REPLACE_WITH_OPERATOR_GENERATED_PUBKEY` placeholder.

The release URLs are already resolved, in the two places they are written — the
`plugins.updater.endpoints` entry in `tauri.conf.json`, and `RELEASE_PAGE_URL` in
`apps/desktop/src/lib/updater.ts`. Both point at `PlainBytes/whip-hand`. If the repo moves
to another owner, update both by hand: GitHub redirects the old slug, so nothing breaks the
day of the move and nothing tells you the values are stale either. The endpoint is the one
already-installed copies poll, so letting it rot is how a release quietly stops reaching
anyone; the `RELEASE_PAGE_URL` is the link a `.deb` user is sent to, so a stale one 404s for
exactly the people who cannot self-update.

`createUpdaterArtifacts` is passed by `release.yml` rather than set in `tauri.conf.json` on
purpose: set globally it would make every `tauri build` demand the signing key, including
local `npm run package` and CI's own packaging job, neither of which should need it just to
prove the bundle still builds.

### Rolling back a bad release (R6)

Every rollback below assumes the updater is actually configured — see "The updater signing
key" above. That matters here specifically: a release built with the placeholder pubkey
installs perfectly well and *then* cannot update, so the failure surfaces only when the next
release fails to reach anyone — at which point none of the rollback below can help, because
the broken copies are no longer listening.

`.github/workflows/release.yml` uploads the CLI binaries, the Linux/Windows bundles, and
`latest.json` into each release — the file every installed copy's Tauri updater polls via
`releases/latest/download/latest.json`. That URL always resolves to whatever GitHub
currently considers the repository's *latest* release, so un-shipping a bad one is a
release-metadata operation, not a rebuild:

- On the bad release's page, **Edit** it and tick **Set as a pre-release**. The repo's
  releases are immutable, but GitHub still allows changing the pre-release and "latest"
  flags, the title and the notes. **Deleting** the release works too, but it permanently
  retires that tag name. Either way GitHub stops considering it "latest", and the URL falls
  back to the most recent full release before it — whose own `latest.json`, uploaded when
  *it* was current, still points at itself, so already-updated clients see no further prompt.
- This does not un-install the bad version from a machine that already updated — it only
  stops the version from reaching anyone else. Whether a given install already has it has to
  be answered separately (`whiphand --version`, or the app's own version string).
- Do this **before** debugging the underlying break. Every minute the bad release stays
  "latest" is another running copy's updater offering it. The fix then ships as a new patch
  version, not as a re-publish of the bad one.

The workflow builds into a **draft** and publishes it last, and immutable releases are why.
Once a release is published, GitHub rejects any further asset upload
(`HTTP 422: Cannot upload assets to an immutable release`), so a flow that publishes first
and builds after cannot work. Drafts are still writable. The `prepare` job creates the draft,
or reuses one an earlier failed run left for the same version, and refuses a version that is
already published or whose tag already exists, since a tag from a deleted immutable release
can never be reused. `publish` attaches `SHA256SUMS` and only then flips `draft` to false. A
build that fails partway therefore leaves a hidden draft, not a half-populated public
release, and never reaches the updater.

Two matrix legs (`ubuntu-24.04`, `windows-latest`) both upload into that draft, addressed
by the id `prepare` outputs rather than by tag. Both also write its `latest.json`
— see the `build` job's `max-parallel: 1`, which exists specifically so the second leg's
read of the current manifest happens after the first leg's write, not concurrently with it
(confirmed by reading `tauri-action`'s `upload-version-json.ts`: it downloads any existing
`latest.json` asset, seeds its `platforms` map from that, and only overwrites the keys for
its own artifacts before re-uploading — a merge on read, not a blind overwrite, but still a
race if two legs read before either writes).
