//! The workflow model (the `Workflow`/`Step` half of `types.ts`). Serialized
//! with absent fields omitted, which is what `stripUndefinedKeys` guarantees
//! on the TS side.

use serde::Serialize;

use crate::js::Record;

/// The reserved pseudo-artifact id for the current stage file (see `types.ts`).
pub const STAGE_REF: &str = "stage";
/// The reserved ref naming every file attached to a run (see `attachments.ts`).
pub const ATTACHMENTS_REF: &str = "attachments";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StepMode {
    Interactive,
    Headless,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EffortLevel {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl EffortLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            EffortLevel::Low => "low",
            EffortLevel::Medium => "medium",
            EffortLevel::High => "high",
            EffortLevel::Xhigh => "xhigh",
            EffortLevel::Max => "max",
        }
    }
}

impl StepMode {
    pub fn as_str(self) -> &'static str {
        match self {
            StepMode::Interactive => "interactive",
            StepMode::Headless => "headless",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnFindings {
    Report,
    Loop,
    Interactive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Capture {
    Note,
    Review,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ManualDefault {
    Continue,
    Abort,
    /// Always put to a human: `--yes` and the desktop's auto-approve never
    /// answer it. Asked like a gate with no default.
    Ask,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Project,
    Workspace,
    Global,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Project => "project",
            Scope::Workspace => "workspace",
            Scope::Global => "global",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WorkflowInput {
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remember: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multiline: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AgentStep {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// The configured actor that fills in `runner`, `model` and `effort` when a run
    /// starts. A resolved workflow has none (see `engine::actors`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    /// Absent in a workflow file when the actor, or `defaults.runner`, names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The model the runner switches to when `model` is overloaded or unavailable (Claude
    /// only; other runners run without it and record a degradation).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_model: Option<String>,
    pub mode: StepMode,
    pub writes: bool,
    pub prompt: String,
    pub output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_paths: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_commits: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<EffortLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub harvest_timeout_ms: Option<u64>,
    /// A headless step's run time limit: past it the runner's process tree is killed and
    /// the step fails. Refused on interactive steps (`harvest_timeout_ms` bounds a harvest).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// The most this step's execution may spend, in USD, across every attempt of it in
    /// the run (retries and resumes included).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_budget_usd: Option<f64>,
    /// Which MCP servers this step may use; replaces the workflow default. `servers` is
    /// never set here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<McpSettings>,
    /// Which plugins this step may use; replaces the workflow default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugins: Option<PluginSettings>,
    /// What this step's context pack holds; replaces the workflow default. Read it
    /// through [`effective_context`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextSetting>,
    /// The built-in tools this step's runner offers the model, in the order written.
    /// Absent: the runner's own default set, as without `tools:`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<BuiltinTool>>,
}

impl AgentStep {
    /// The step's runner id, once actors are resolved: every agent step of a running
    /// workflow has one. Empty, which names no runner, before that.
    pub fn runner_id(&self) -> &str {
        self.runner.as_deref().unwrap_or_default()
    }
}

/// One name of a `tools:` list: a runner-neutral family of built-in tools that each
/// adapter maps to its runner's own tool names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BuiltinTool {
    /// Reading files.
    Read,
    /// Finding files and searching their content.
    Search,
    /// Creating and changing files.
    Edit,
    /// Running shell commands.
    Shell,
    /// Fetching and searching the web.
    Web,
    /// Handing work to a subagent.
    Task,
}

impl BuiltinTool {
    /// Every name, in the order the reference lists them.
    pub const ALL: [BuiltinTool; 6] = [
        BuiltinTool::Read,
        BuiltinTool::Search,
        BuiltinTool::Edit,
        BuiltinTool::Shell,
        BuiltinTool::Web,
        BuiltinTool::Task,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            BuiltinTool::Read => "read",
            BuiltinTool::Search => "search",
            BuiltinTool::Edit => "edit",
            BuiltinTool::Shell => "shell",
            BuiltinTool::Web => "web",
            BuiltinTool::Task => "task",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CommandStep {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    pub run: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<Record<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// `expect_exit: 0` is normalized to `[0]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expect_exit: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

/// `manual` and `approval` share this shape.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ManualStep {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    pub title: String,
    pub instructions: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture: Option<Capture>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_diff: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<ManualDefault>,
    /// Files whose SHA-256 the run records on this step's row when the gate
    /// is answered *continue*: what the human approved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attest: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoopStep {
    pub id: String,
    pub steps: Vec<Step>,
    pub until: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_iterations: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_exhausted: Option<OnFindings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StagesStep {
    pub id: String,
    pub items: String,
    pub steps: Vec<Step>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_retries: Option<u64>,
    /// Id of an earlier sibling loop a gate rejection sends the run back to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replan: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Step {
    Agent(AgentStep),
    Command(CommandStep),
    Manual(ManualStep),
    Approval(ManualStep),
    Loop(LoopStep),
    Stages(StagesStep),
}

impl Step {
    pub fn id(&self) -> &str {
        match self {
            Step::Agent(s) => &s.id,
            Step::Command(s) => &s.id,
            Step::Manual(s) | Step::Approval(s) => &s.id,
            Step::Loop(s) => &s.id,
            Step::Stages(s) => &s.id,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Step::Agent(_) => "agent",
            Step::Command(_) => "command",
            Step::Manual(_) => "manual",
            Step::Approval(_) => "approval",
            Step::Loop(_) => "loop",
            Step::Stages(_) => "stages",
        }
    }

    /// A leaf step's `inputs:`; containers have none.
    pub fn inputs(&self) -> &[String] {
        let inputs = match self {
            Step::Agent(s) => &s.inputs,
            Step::Command(s) => &s.inputs,
            Step::Manual(s) | Step::Approval(s) => &s.inputs,
            Step::Loop(_) | Step::Stages(_) => return &[],
        };
        inputs.as_deref().unwrap_or(&[])
    }

    /// The artifact a leaf step writes, when it writes one.
    pub fn output(&self) -> Option<&str> {
        match self {
            Step::Agent(s) => Some(&s.output),
            Step::Command(s) => s.output.as_deref(),
            Step::Manual(s) | Step::Approval(s) => s.output.as_deref(),
            Step::Loop(_) | Step::Stages(_) => None,
        }
    }

    pub fn verdict(&self) -> bool {
        match self {
            Step::Agent(s) => s.verdict == Some(true),
            Step::Command(s) => s.verdict == Some(true),
            Step::Manual(s) | Step::Approval(s) => s.verdict == Some(true),
            Step::Loop(_) | Step::Stages(_) => false,
        }
    }

    pub fn enabled(&self) -> Option<bool> {
        match self {
            Step::Agent(s) => s.enabled,
            Step::Command(s) => s.enabled,
            Step::Manual(s) | Step::Approval(s) => s.enabled,
            Step::Loop(s) => s.enabled,
            Step::Stages(s) => s.enabled,
        }
    }

    pub fn as_manual(&self) -> Option<&ManualStep> {
        match self {
            Step::Manual(s) | Step::Approval(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_loop(&self) -> Option<&LoopStep> {
        match self {
            Step::Loop(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_stages(&self) -> Option<&StagesStep> {
        match self {
            Step::Stages(s) => Some(s),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Workflow {
    /// `version:` — the workflow format version the file declares; absent means 1
    /// (see [`crate::schema::WORKFLOW_FORMAT_VERSION`]). Kept as written so a save
    /// writes back only what the file had.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Record<WorkflowInput>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_findings: Option<OnFindings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<WorktreeSetting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<McpSettings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plugins: Option<PluginSettings>,
    /// The default context pack of every agent step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextSetting>,
    /// What the whole run may spend; `whiphand run --max-cost` overrides it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget: Option<RunBudget>,
    pub steps: Vec<Step>,
}

/// `budget:` at the workflow root: the most a run may record spending, in USD, across
/// every step and attempt (a resume's earlier attempts included). The engine checks it
/// before each agent spawn.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct RunBudget {
    pub usd: f64,
}

/// A `context:` key, at workflow level or on an agent step: what the engine packs into
/// the agent's prompt so it need not rediscover it. `None` (`context: none`) stays
/// distinct from absent: on a step it turns a workflow default off.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextSetting {
    None,
    /// A mapping. An absent key means its default (see [`EffectiveContext`]), so a
    /// mapping turns on only what it names; absent stays distinct for round trips.
    Pack {
        inputs: Option<ContextInputs>,
        diff: Option<ContextDiff>,
        tests: Option<ContextTests>,
    },
}

/// How the step's `inputs:` artifacts reach it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextInputs {
    /// Their contents, in the prompt.
    Inline,
    /// Their paths only: the prompt every step gets without `context:`.
    Paths,
}

impl ContextInputs {
    pub fn as_str(self) -> &'static str {
        match self {
            ContextInputs::Inline => "inline",
            ContextInputs::Paths => "paths",
        }
    }
}

/// Whether the working tree's diff against HEAD goes in the prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextDiff {
    /// `diff: false`.
    Off,
    /// `diff: true` (`max_kb: None`, the engine's own cap) or `diff: { max_kb: n }`.
    On { max_kb: Option<u64> },
}

/// How much of a test log among the step's inputs goes in the prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextTests {
    Tail,
    Full,
    None,
}

impl ContextTests {
    pub fn as_str(self) -> &'static str {
        match self {
            ContextTests::Tail => "tail",
            ContextTests::Full => "full",
            ContextTests::None => "none",
        }
    }
}

/// One agent step's context pack, with every default applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectiveContext {
    /// Default `Paths`.
    pub inputs: ContextInputs,
    /// Default `Off`; always `Off` on an interactive step.
    pub diff: ContextDiff,
    /// Default `None`; always `None` on an interactive step.
    pub tests: ContextTests,
}

impl EffectiveContext {
    /// Everything at its default: the prompt a step gets without `context:`.
    const NOTHING: EffectiveContext = EffectiveContext {
        inputs: ContextInputs::Paths,
        diff: ContextDiff::Off,
        tests: ContextTests::None,
    };
}

/// The context pack `step` gets: its own `context:` when it has one (it replaces the
/// workflow's wholesale, never merges key by key), else the workflow's. `None` when
/// there is nothing to pack: no `context:` anywhere, `context: none`, or a mapping that
/// leaves every key at its default — the step's prompt is then exactly as without it.
///
/// An interactive step never gets the diff or a test log: validation refuses `diff` and
/// `tests` on its own `context:`, and here they are dropped from a workflow default.
pub fn effective_context(workflow: &Workflow, step: &AgentStep) -> Option<EffectiveContext> {
    let setting = step.context.as_ref().or(workflow.context.as_ref())?;
    let ContextSetting::Pack {
        inputs,
        diff,
        tests,
    } = setting
    else {
        return None;
    };
    let headless = step.mode == StepMode::Headless;
    let resolved = EffectiveContext {
        inputs: inputs.unwrap_or(ContextInputs::Paths),
        diff: diff.filter(|_| headless).unwrap_or(ContextDiff::Off),
        tests: tests.filter(|_| headless).unwrap_or(ContextTests::None),
    };
    (resolved != EffectiveContext::NOTHING).then_some(resolved)
}

/// The workflow's `worktree:` key. `Disabled` (`worktree: false`) stays distinct from
/// absent so a saved file round-trips byte for byte.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum WorktreeSetting {
    Disabled,
    /// `base` and `branch` are raw templates; `None` means the default. `sync: None` means
    /// the default too, which is on.
    Enabled {
        base: Option<String>,
        branch: Option<String>,
        sync: Option<bool>,
    },
}

/// An `allow:` or `deny:` list. `Allow(vec![])` means "none" and stays distinct from an
/// absent restriction; `Deny(vec![])` is valid and does nothing.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Restriction {
    Allow(Vec<String>),
    Deny(Vec<String>),
}

/// An `mcp:` block. `servers` only appears at workflow level.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct McpSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub servers: Option<Record<McpServerDef>>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub restriction: Option<Restriction>,
}

/// A `plugins:` block.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PluginSettings {
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub restriction: Option<Restriction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum McpRemoteKind {
    Http,
    Sse,
}

impl McpRemoteKind {
    pub fn as_str(self) -> &'static str {
        match self {
            McpRemoteKind::Http => "http",
            McpRemoteKind::Sse => "sse",
        }
    }
}

/// A server a workflow brings: a local process, or a remote endpoint.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum McpServerDef {
    Stdio {
        command: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        args: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        env: Option<Record<String>>,
    },
    Remote {
        #[serde(rename = "type")]
        kind: McpRemoteKind,
        url: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        headers: Option<Record<String>>,
    },
}
