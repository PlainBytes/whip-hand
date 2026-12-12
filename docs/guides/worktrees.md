# Worktrees and workspaces

A run can work in your checkout, or in its own git worktree on a new branch. A worktree lets two
runs, or a run and you, work at the same time without touching each other's files.

## Running in a worktree

A workflow asks for one with `worktree:`:

```yaml
worktree:                          # or worktree: true, or worktree: false
  base: "{{ inputs.base }}"        # the revision to branch from; default HEAD
  branch: "feature/{{ run.slug }}" # the new branch; default whiphand/{{ run.slug }}
  sync: true                       # start from the base's fetched upstream; default true
```

The `develop` and `factory` starter workflows ask for one; `iterate` doesn't, and works on the
branch you are on. For one run:

```sh
whiphand run iterate --input feature=x --worktree      # a worktree even if the workflow doesn't ask
whiphand run develop --input feature=x --no-worktree   # your checkout even if it does
```

The desktop's New Run dialog has the same switch. A resumed run always returns to the tree it
started in.

Each worktree is under `<data dir>/wt/<suffix>-<short-slug>`, where `<suffix>` is the random tail
of the run id and the slug is the first 16 characters of the run's name (just `<suffix>` for an
unnamed run). Your main checkout is never touched, so you
can start two features at once.

Steps run in the worktree, and the run's review screens show its diff. The run's own folder (its
artifacts and log) stays in the workspace's data dir, and `{{ run.workdir }}` and
`$WHIPHAND_WORKDIR` name the tree the steps run in. A command step's `cwd` is relative to that tree.

## Starting from the remote

With `sync: true` (the default), a run whose `base` is a branch with an upstream fetches it first
and starts from the remote's commit when your local branch is behind or level, so a run starts
from your trunk's latest state. It never checks out, pulls or moves your local branch, so the
main checkout and other runs never collide over it.

It falls back to the local `base` when the base isn't a branch with an upstream, when the fetch
fails (offline, no credentials), or when your local branch has commits the remote lacks. A
fallback is noted in the run log and never fails the run. Set `sync: false` to always start from
the local base without fetching.

`whiphand init` writes starter workflows to new workspaces only, so a workspace set up by an
earlier version keeps its old `develop` until you replace it with
`whiphand restore-workflows develop --replace`.

## Continuing in a run's worktree

To make a few more changes on a branch a run made, or to fix its pull request, start a new run in
that run's worktree:

```sh
whiphand run develop --input feature=y --in-worktree 20260907-141233-a3f1
```

It is a new run, with its own id and steps, on the earlier run's branch. Nothing is created or
fetched, and the workflow's own `worktree:` is ignored. It is refused while another run is using
the worktree, or when the worktree is gone or on another branch.

## Removing worktrees

Deleting a run removes its worktree, unless another run still uses it. A worktree with
uncommitted or untracked changes is kept unless you confirm discarding them. Pruning old runs
(`runs.max_retained`) skips such worktrees.

```sh
whiphand worktree remove 20260907-141233-a3f1           # remove it, keep the run
whiphand worktree remove 20260907-141233-a3f1 --force   # discard its changes too
```

`worktree remove` names any other runs that shared the worktree; those can no longer be resumed.
Branches are never deleted: the work on them is yours to merge or drop.

## Several repositories in one workspace

For work across repositories, open the folder that holds them as the workspace, such as `~/src`
with `~/src/api` and `~/src/web` in it. When that folder isn't a git repository itself, each run
can pick a **work directory**:

```sh
whiphand run develop -C ~/src --input feature=x --subdir api
```

The desktop's New Run dialog and the terminal UI's new-run form offer the same choice, listing the
repositories found one or two levels down. Steps run there, and the git checks, the diff and
worktrees use that repository as if you had opened it on its own. Runs, workflows, config and
worktree folders stay with the workspace, and the desktop's Files view still shows the whole
folder. Leaving the choice at the workspace root works as before, with no git checks and no
worktree. A resumed or continued run keeps the work directory it started in.

## Next

- [Starter workflows](starter-workflows.md#develop): `develop` and `factory` run in worktrees.
- [Configuration](../reference/configuration.md): where the data dir is.
