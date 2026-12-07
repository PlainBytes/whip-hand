//! Renders the webview's `protocol.gen.ts`: every wire type, the names the
//! client imports for each method's params and result, and the method and
//! notification maps. `tests/codegen.rs` fails when the checked-in file is
//! stale; `WHIPHAND_UPDATE_PROTOCOL=1` rewrites it.

use ts_rs::TS;

use crate::*;

/// The core-owned types the generated file refers to by name.
const CORE_TYPES: &str = "ConfigKey, ManualRequest, PartialConfig, RunDetail, RunSummary, WhiphandEvent, Workflow, WorkspaceConfig";

macro_rules! decls {
    ($($t:ty),* $(,)?) => {
        {
            // Defaults, not `Config::from_env()`: the checked-in file must
            // not change with whoever's TS_RS_* variables are set.
            let cfg = ts_rs::Config::default();
            vec![$(<$t as TS>::decl(&cfg)),*]
        }
    };
}

fn declarations() -> Vec<String> {
    decls![
        Request,
        RpcError,
        Response,
        Notification,
        Scope,
        JobStatus,
        ManualChoice,
        AwaitReason,
        Stream,
        PtyExitReason,
        FileComment,
        WorkflowFieldProblem,
        Empty,
        WindowsPtyBackend,
        WindowsPty,
        HelloResult,
        WorkdirParams,
        WorkflowListEntry,
        WorkflowRefParams,
        PathResult,
        UpdateWorkflowParams,
        DeleteWorkflowResult,
        CloneWorkflowParams,
        ShippedWorkflowStatus,
        ListShippedWorkflowsParams,
        ShippedWorkflowEntry,
        ListShippedWorkflowsResult,
        RestoreWorkflowsParams,
        RestoreOutcome,
        RestoredWorkflow,
        RestoreWorkflowsResult,
        ValidateWorkflowParams,
        ValidateWorkflowResult,
        InitStorage,
        InitWorkflowsMode,
        InitWorkspaceParams,
        InitWorkspaceResult,
        OptionalWorkdirParams,
        ToolGroup,
        DoctorRow,
        ListModelsParams,
        ModelInfo,
        ModelSource,
        ModelListRow,
        ListModelsResult,
        ListCatalogParams,
        CatalogOrigin,
        CatalogSource,
        McpServerInfo,
        McpListRow,
        PluginInfoRow,
        PluginListRow,
        ListMcpServersResult,
        ListPluginsResult,
        ConfigLayerInfo,
        ConfigGetResult,
        ConfigSetParams,
        OkTrue,
        OkResult,
        AttachmentSource,
        PathAttachment,
        Base64Attachment,
        RestrictionOverrideMode,
        RestrictionOverride,
        TargetRestrictionOverride,
        RunRestrictionOverrides,
        StartRunParams,
        JobIdResult,
        ResumeRunParams,
        JobParams,
        RunRefParams,
        CancelRunParams,
        DeleteRunParams,
        DeleteRefusal,
        DeleteRunResult,
        SetRunLockedParams,
        SetRunLockedResult,
        RenameRunParams,
        RenameRunResult,
        PruneRunsParams,
        PruneFailure,
        PruneRunsResult,
        ResolveManualParams,
        ListRunsResult,
        GetRunResult,
        ReadRunLogParams,
        GetWorkingDiffParams,
        ReadRunLogResult,
        DiffStatus,
        WorkingDiffFile,
        WorkingDiff,
        GetWorkingDiffResult,
        ListWorkDirsParams,
        ListWorkDirsResult,
        ArtifactEncoding,
        ArtifactRefParams,
        ReadArtifactParams,
        ReadArtifactResult,
        WriteArtifactParams,
        WriteArtifactResult,
        StatArtifactResult,
        PtyInputParams,
        PtyResizeParams,
        RecentWorkspace,
        WindowState,
        ThemePreference,
        RunsRetention,
        WorkspaceMemory,
        DraftAttachment,
        RunDraft,
        RunTabRef,
        RunTabsState,
        AppState,
        TouchRecentWorkspaceParams,
        RecentWorkspacesResult,
        SetWorkspacePinnedParams,
        ForgetWorkspaceParams,
        SetSecretParams,
        DeleteSecretParams,
        SecretsResult,
        WorkspaceGit,
        WorkspaceStorage,
        WorkspaceDetails,
        DescribeWorkspacesResult,
        EditorPreference,
        TuiPreferences,
        DetachKey,
        SetUiStateParams,
        SaveRunDraftParams,
        DeleteRunDraftParams,
        SetRunTabsParams,
        StashDraftAttachmentParams,
        StashDraftAttachmentResult,
        ListRecentRunsParams,
        ListRecentRunsResult,
        PtySize,
        JobSummary,
        PtyAwaiting,
        PtyScrollback,
        LogLine,
        LogScrollback,
        JobScrollback,
        GetJobScrollbackResult,
        RemoteAccessState,
        RemoteAccessSetParams,
        WhiphandEventParams,
        RunStateChangedParams,
        PtyStartedParams,
        PtyResizedParams,
        PtyDataParams,
        PtyExitParams,
        PtyAwaitParams,
        StepLogParams,
        ManualRequestParams,
        ManualResolvedParams,
        RemoteAccessChangedParams,
    ]
}

/// The Rust type aliases, which ts-rs cannot see, as TS aliases.
const ALIASES: &[(&str, &str)] = &[
    ("HelloParams", "Empty"),
    ("ListWorkflowsParams", "WorkdirParams"),
    ("ListWorkflowsResult", "WorkflowListEntry[]"),
    ("GetWorkflowParams", "WorkflowRefParams"),
    ("GetWorkflowResult", "Workflow"),
    ("CreateWorkflowParams", "WorkflowRefParams"),
    ("CreateWorkflowResult", "PathResult"),
    ("UpdateWorkflowResult", "PathResult"),
    ("DeleteWorkflowParams", "WorkflowRefParams"),
    ("CloneWorkflowResult", "PathResult"),
    ("ListMcpServersParams", "ListCatalogParams"),
    ("ListPluginsParams", "ListCatalogParams"),
    ("DoctorParams", "OptionalWorkdirParams"),
    ("DoctorResult", "DoctorRow[]"),
    ("ConfigGetParams", "OptionalWorkdirParams"),
    ("ConfigSetResult", "OkTrue"),
    ("StartRunResult", "JobIdResult"),
    ("ResumeRunResult", "JobIdResult"),
    ("CancelRunResult", "OkResult"),
    ("EndSessionParams", "JobParams"),
    ("EndSessionResult", "OkResult"),
    ("ResolveManualResult", "OkResult"),
    ("ListRunsParams", "WorkdirParams"),
    ("GetRunParams", "RunRefParams"),
    ("GetRunWorkflowParams", "RunRefParams"),
    ("StatArtifactParams", "ArtifactRefParams"),
    ("PtyInputResult", "OkTrue"),
    ("PtyResizeResult", "OkTrue"),
    ("GetAppStateParams", "Empty"),
    ("GetAppStateResult", "AppState"),
    ("TouchRecentWorkspaceResult", "RecentWorkspacesResult"),
    ("SetWorkspacePinnedResult", "RecentWorkspacesResult"),
    ("DescribeWorkspacesParams", "Empty"),
    ("ForgetWorkspaceResult", "RecentWorkspacesResult"),
    ("ListSecretsParams", "WorkdirParams"),
    ("ListSecretsResult", "SecretsResult"),
    ("SetSecretResult", "SecretsResult"),
    ("DeleteSecretResult", "SecretsResult"),
    ("SetUiStateResult", "OkTrue"),
    ("SaveRunDraftResult", "OkTrue"),
    ("DeleteRunDraftResult", "OkTrue"),
    ("SetRunTabsResult", "OkTrue"),
    ("ListJobsParams", "Empty"),
    ("ListJobsResult", "JobSummary[]"),
    ("GetJobScrollbackParams", "JobParams"),
    ("RemoteAccessGetParams", "Empty"),
    ("RemoteAccessGetResult", "RemoteAccessState"),
    ("RemoteAccessSetResult", "RemoteAccessState"),
    ("RemoteAccessRotateTokenParams", "Empty"),
    ("RemoteAccessRotateTokenResult", "RemoteAccessState"),
    ("AppStateChangedParams", "AppState"),
];

/// The whole generated file.
pub fn generate() -> String {
    let mut out = String::new();
    out.push_str(
        "// Generated by crates/whiphand-protocol (tests/codegen.rs). Do not edit:\n\
         // change the Rust types, then run with WHIPHAND_UPDATE_PROTOCOL=1.\n\n",
    );
    out.push_str(&format!(
        "import type {{ {CORE_TYPES} }} from './core-types.ts';\n\n"
    ));
    out.push_str("export const PROTOCOL_VERSION = 1;\n\n");
    out.push_str(
        "export const ErrorCode = {\n  ParseError: -32700,\n  MethodNotFound: -32601,\n  \
         InvalidParams: -32602,\n  ServerError: -32000,\n} as const;\n\n",
    );
    for decl in declarations() {
        out.push_str("export ");
        out.push_str(decl.trim());
        out.push_str("\n\n");
    }
    for (name, target) in ALIASES {
        out.push_str(&format!("export type {name} = {target};\n"));
    }
    out.push_str("\n/** Every method's params and result. */\nexport interface MethodMap {\n");
    for (method, params, result) in METHODS {
        out.push_str(&format!(
            "  {method}: {{ params: {params}; result: {result} }};\n"
        ));
    }
    out.push_str("}\n\nexport type MethodName = keyof MethodMap;\n\n");
    out.push_str("/** Every notification's params. */\nexport interface NotificationMap {\n");
    for (name, params) in NOTIFICATIONS {
        out.push_str(&format!("  {name}: {params};\n"));
    }
    out.push_str("}\n\nexport type NotificationName = keyof NotificationMap;\n");
    out
}
