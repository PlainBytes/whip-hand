# Costs and budgets

Every agent step spends money or premium requests. Whiphand records what each step spent, can
stop a step or a run at a limit, and reports the spend across runs.

## What a run shows

The CLI, the terminal UI and the desktop app show what agent steps, stages and the run spent in
USD (`$0.42`). The terminal UI's Costs tab and the desktop's run page break it down into turns,
tokens by kind, premium requests, models and steps. A step that ran more than once (a retry, a
stage attempt, a resume) counts every attempt's cost.

Some spend isn't reported in USD: copilot reports premium requests, and an interactive session's
cost isn't recorded (a claude session's harvest is). Those count as $0 against a budget, and the
run log says so.

## Limiting one step

Two agent-step fields bound what one step may take:

```yaml
- id: execute
  runner: claude
  mode: headless
  timeout_ms: 1800000      # cancel the step after 30 minutes
  max_budget_usd: 2        # stop it once it has spent $2, counting every attempt
```

- `timeout_ms` cancels a headless step that runs past it, ending its whole process tree. It isn't
  allowed on interactive steps, which use `harvest_timeout_ms` instead (default 300000, five
  minutes) to bound the harvest.
- `max_budget_usd` counts every attempt of the step in the run. Before each spawn, the step fails
  if nothing is left; claude also gets the remainder as its own `--max-budget-usd`, so it stops
  itself. On every runner, a step whose recorded cost went over fails after it ends. Copilot
  reports no USD, so its steps are never stopped for cost, and the run log says so.

Both fail the step the ordinary way, so the run can be resumed from it.

**`fallback_model:`** names a model claude may switch to when the step's `model` is overloaded
or unavailable. Copilot and opencode have no such option; the step runs on its `model` alone and
the run log says so.

## Limiting a run

```yaml
budget:
  usd: 10
```

`budget.usd` at the top of a workflow caps what a whole run may spend. Before every agent spawn,
the run stops once its recorded cost reaches the budget, failed and resumable. Claude steps also
get the run's remainder as their own limit, so in a claude workflow the budget is usually reached
by claude stopping itself. `--max-cost`
replaces the budget for one run:

```sh
whiphand run examples/cycle.yaml --input feature=x --max-cost 5
whiphand run --resume 20260907-141233-a3f1 --extra-budget 2
```

`--extra-budget <usd>` on a resume raises, by that amount, whichever budget ran out: the run's,
the step's own `max_budget_usd`, or both. A budget stop resumed without extra budget stops again
before its first spawn. In the desktop app, Resume on a run a budget stopped asks for the extra
amount.

## Making steps cheaper

Each spawn pays for the tool definitions and system prompt its runner loads, whether the step
uses them or not. `iterate`, `develop` and `factory` keep headless steps lean, and you can do the
same:

- **`tools:`** lists the tool families a step gets: `read`, `search`, `edit`, `shell`, `web` and
  `task`. On one claude install, a headless spawn carried about 30.6k prompt tokens by default and
  about 9k with a tool list and plugins and MCP off. A step's artifact always stays writable.
  `tools:` saves tokens; it is not a permission, so use `writes: false` to stop a step editing.
- **`mcp: { allow: [] }`** and **`plugins: { allow: [] }`** keep servers and plugins out of a
  step. See [MCP servers and plugins](mcp-and-plugins.md).
- **`context:`** packs a reviewer's inputs, the diff and the test log into its prompt, so it
  doesn't spend turns reading them. See
  [Writing workflows](writing-workflows.md#passing-work-between-steps).
- **`effort:`** and a smaller `model:` for steps that don't need the strongest model. Set them on
  the step, or on an [actor](../reference/configuration.md#actors) that several steps name with
  `actor:`, so one change in your config applies to all of them. The starter workflows
  [use actors](starter-workflows.md#actors).

## The cost report

```sh
whiphand report --since 7d
whiphand report --workflow factory --csv > cost.csv
```

`whiphand report` sums the runs under the workspace's runs folder, per workflow and step. It reads
only the runs' `run.json` files and spends nothing. Dry runs are left out, and a run folder it
can't read is skipped with a warning.

| Column | Meaning |
|---|---|
| runs | Runs in which the step ran at least once. |
| spawns | The step's executions, retries included. A gate's execution is its question. |
| retries | Executions that ran something again: a stage's later attempts, and a run after a resume. |
| rejected | Gates answered *request changes* or *abort*. |
| fix rounds | On a loop line, the rounds past the first. For `factory`'s `ci-loop`, the CI fix rounds. |
| cost, turns, tokens | Cost in USD (every attempt), turns, and input, output, cache read and cache write tokens (the latest attempt). |

A figure a runner didn't report (copilot and opencode tokens, runs recorded before usage was)
shows `—`, not `0`. A figure only some of a step's executions reported is marked `*`. `--csv`
prints a header row, then one row per workflow and step, with a `usage_reported` column so you
can tell a partial sum from a complete one.

`--since` takes a date (`2026-12-01`, UTC) or an age (`12h`, `7d`, `2w`).

## Next

- [CLI reference](../reference/cli.md#run): `--max-cost`, `--extra-budget` and the rest.
- [MCP servers and plugins](mcp-and-plugins.md): leaner steps.
