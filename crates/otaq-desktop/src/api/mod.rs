//! The request table: the door's one request call lands here and is dispatched by the area before the dot of its
//! method name (`"service.status"` → `service`). Each area has its own `api/<area>.rs` with a
//! `pub async fn request(app, method, params)` that matches its full method names and ends with
//! `_ => Err(unknown(method))`, and one line in the [`areas!`] list below.

use serde::Serialize;
use serde_json::Value;

use crate::App;
pub use crate::service::RequestError;
#[cfg(test)]
pub use agent_panel::{
    AnswerParams as AgentAnswerParams, EndParams as AgentPanelEndParams, Ended as AgentPanelEnded,
    Params as AgentPanelParams, ProjectOnly as AgentPanelProjectParams,
    RenameParams as AgentPanelRenameParams, ResumeParams as AgentPanelResumeParams,
    SendParams as AgentPanelSendParams, UndoParams as AgentPanelUndoParams,
};
#[cfg(test)]
pub use agent_tools::{
    DisconnectOutcome as AgentToolDisconnectOutcome, HiddenParams as AgentToolHiddenParams,
    MaybeToolParams as AgentToolsRecheckParams, OneTool as AgentToolParams,
    SignIn as AgentToolSignIn, ViewParams as AgentToolsViewParams,
};
#[cfg(test)]
pub use apply_now::export_types as export_apply_now_types;
#[cfg(test)]
pub use attachments::export_types as export_attachment_types;
pub use attachments::{
    clear as clear_staged_attachments, image_bytes as box_image_bytes,
    name_from_header as attachment_name, stage as stage_attachment,
};
#[cfg(test)]
pub use board::{
    DragBackParams as BoardDragBackParams, DropParams as BoardDropParams,
    MenuParams as CardMenuParams, SearchParams, SetViewParams as BoardSetViewParams,
    TicketParams as BoardTicketParams,
};
#[cfg(test)]
pub use dependencies::export_types as export_dependency_types;
#[cfg(test)]
pub use drawer::{
    Gallery as DrawerGallery, Params as DrawerParams, TabParams as DrawerTabParams,
    View as DrawerView,
};
#[cfg(test)]
pub use editor::{
    BranchesParams as EditorBranchesParams, CompareEntry as EditorCompareEntry,
    CompareParams as EditorCompareParams, SaveOutcome as EditorSaved,
    SaveParams as EditorSaveParams, SourceModeParams as EditorSourceModeParams, View as EditorView,
};
#[cfg(test)]
pub use file_links::{FileLinkCheck, FileLinksFind};
#[cfg(test)]
pub use files::{
    AddParams as FilesCommentAdd, BarParams as FilesBarParams, FileParams as FilesFileParams,
    IdParams as FilesCommentId, Load as FilesLoad, ModeParams as FilesModeParams,
    Params as FilesParams, ReviewNotes as FilesReviewNotes, SearchParams as FilesSearchParams,
    TextParams as FilesCommentText, TreeParams as FilesTreeParams,
};
#[cfg(test)]
pub use files_view::export_types as export_files_view_types;
#[cfg(test)]
pub use flow_board::export_types as export_flow_board_types;
#[cfg(test)]
pub use flow_editor::export_types as export_flow_editor_types;
#[cfg(test)]
pub use hints::Params as HintParams;
#[cfg(test)]
pub use keymap::Keymap;
#[cfg(test)]
pub use layout::WidthParams as LayoutWidthParams;
#[cfg(test)]
pub use new_work::export_types as export_new_work_types;
#[cfg(test)]
pub use notices::{DismissBanner, HoldToast, NoticesProject, NotificationOpen, ToastId};
#[cfg(test)]
pub use noyan_button::export_types as export_noyan_button_types;
#[cfg(test)]
#[cfg(test)]
pub use onboarding::{
    AddOutcome as AddProjectOutcome, FormParams as AddProjectParams, Start as OnboardingStart,
};
#[cfg(test)]
pub use overview::export_types as export_overview_types;
#[cfg(test)]
pub use palette::{Use as PaletteUse, ViewParams as PaletteParams};
#[cfg(test)]
pub use pause::export_types as export_pause_types;
#[cfg(test)]
pub use pr::{
    Answer as PrAnswer, CheckParams as PrCheckParams, ConfirmParams as PrConfirmParams,
    EditParams as PrEditParams, OpenParams as PrOpenParams, Params as PrParams,
    StartParams as PrStartParams,
};
#[cfg(test)]
pub use project_settings::export_types as export_project_settings_types;
#[cfg(test)]
pub use recovery::{
    CleanupParams, GroupParams as CleanupGroupParams, ResumeParams as RecoveryResumeParams,
    SummaryParams as AfterRestartParams, ToggleParams as CleanupToggleParams,
    WarmParams as CleanupWarmClearParams,
};
pub use report::OpenReports;
#[cfg(test)]
pub use report::export_types as export_report_types;
#[cfg(test)]
pub use repos_guide::export_types as export_repos_guide_types;
#[cfg(test)]
pub use review::{
    Available as ReviewAvailable, ChangeParams as DecisionChangeParams,
    ChangeViewParams as DecisionChangeViewParams, MergeIntoParams, MergeParams as LocalMergeParams,
    Params as ReviewParams, SendBackParams, export_check_types as export_review_check_types,
};
#[cfg(test)]
pub use run::{
    CommandOpenParams as RunCommandOpenParams, CommandOpened as RunCommandOpened,
    CommandParams as RunCommandParams, OpenParams as RunOpenParams, Params as RunParams,
    RepoParams as RunCommandRepoParams, SaveParams as RunCommandSaveParams, ShellTabParams,
    Started as RunStarted, SuggestionParams as RunCommandSuggestionParams,
};
#[cfg(test)]
pub use sections::NoteRequest as CreateFromNoteParams;
#[cfg(test)]
pub use sections::{
    AnswerMessage as AnswerMessageParams, HistoryView, MessagesView, Params as SectionParams,
    ResumeMessage as ResumeMessageParams,
};
#[cfg(test)]
pub use settings::{
    SettingsEdit, SettingsLink, SettingsProject, SettingsRevealParams, export_flow_types,
};
#[cfg(test)]
pub use sheet::AnswerAgentParams as SheetAnswerAgentParams;
#[cfg(test)]
pub use sheet::NotesGallery as OptionNotesGallery;
#[cfg(test)]
pub use sheet::{
    ActionParams as SheetActionParams, AnswerParams as SheetAnswerParams,
    CardParams as SheetCardParams, ChoiceParams as SheetChoiceParams,
    CloseDialog as SheetCloseDialog, Load as SheetLoad, MenuParams as SheetMenuParams,
    Params as SheetParams, ParentParams as SheetParentParams,
    PriorityParams as SheetPriorityParams, SendAgainParams as SheetSendAgainParams,
    Sent as SheetSent, SubmitDialog as SheetSubmitDialog, SubmitParams as SheetSubmitParams,
    ViewParams as SheetViewParams,
};
#[cfg(test)]
pub use shell::{
    DigitParams, Header as HeaderView, Params as ShellParams, Quick as QuickSwitcherView,
    QuickParams, Rail as RailView, StepParams,
};
#[cfg(test)]
pub use strip::export_types as export_strip_types;
#[cfg(test)]
pub use terminal::{
    TerminalDetach, TerminalFocus, TerminalInput, TerminalLink, TerminalResize, TerminalSettings,
};
#[cfg(test)]
pub use terminal_tab::{
    DeliverParams as TerminalTabDeliverParams, Load as TerminalTabLoad, Params as TerminalTabParams,
};
#[cfg(test)]
pub use theme::{ActiveTheme, ThemeModePick, ThemeParams, ThemePick};
#[cfg(test)]
pub use ticket_comments::export_types as export_ticket_comment_types;
#[cfg(test)]
pub use tools::Opened as ToolTerminalOpened;
#[cfg(test)]
pub use updates::export_types as export_updates_types;
pub use updates::{restart as restart_for_update, restart_label, start as start_updates};
#[cfg(test)]
pub use usage::{Ask as UsageDataAsk, UsageChoice};
pub use window::{WindowFocus, follow_window_focus, window_focused, window_hidden, window_shown};

/// Declares each area's module and its arm of [`request`]: one line per area.
macro_rules! areas {
    ($($area:ident,)*) => {
        $(mod $area;)*

        pub async fn request(app: &App, method: &str, params: Value) -> Result<Value, RequestError> {
            // Counted only when the user agreed to send usage data (d0085); the params are looked at, never kept.
            app.usage.record(method, &params);
            let answer = match method.split_once('.').map_or(method, |(area, _)| area) {
                $(stringify!($area) => $area::request(app, method, params).await,)*
                _ => Err(unknown(method)),
            };
            // The dialog's answer or Settings' switch: the sender follows at once.
            if answer.is_ok() && matches!(method, "usage.choose" | "settings.edit") {
                let _ = usage::sync(app).await;
            }
            answer
        }
    };
}

areas! {
    attachments,
    service,
    theme,
    window,
    keymap,
    keyboard,
    shortcuts,
    layout,
    terminal,
    file_links,
    gallery,
    shell,
    notices,
    hints,
    sheet,
    board,
    settings,
    project_settings,
    repos_guide,
    drawer,
    onboarding,
    tools,
    sections,
    editor,
    files,
    files_view,
    terminal_tab,
    review,
    strip,
    pr,
    recovery,
    run,
    usage,
    agent_panel,
    noyan_button,
    noyan_settings,
    new_work,
    agent_tools,
    limits,
    palette,
    pause,
    flow_editor,
    flow_board,
    apply_now,
    ticket_comments,
    report,
    overview,
    dependencies,
    move_app,
    updates,
}

/// Reads the user's answer once the service answers, then sends the counts every [`crate::usage::FLUSH_EVERY`]
/// (nothing while the answer isn't yes).
pub async fn usage_loop(app: std::sync::Arc<App>) {
    while usage::sync(&app).await.is_err() {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
    loop {
        tokio::time::sleep(crate::usage::FLUSH_EVERY).await;
        let _ = usage::sync(&app).await;
        app.usage.flush().await;
    }
}

/// The door's request: [`request`] on its own task, so a handler that panics still answers. A panic would otherwise
/// leave the page's call waiting for ever, and a screen waiting on its view draws nothing at all; answered as an
/// error, the screen says what went wrong instead.
pub async fn answer(
    app: std::sync::Arc<App>,
    method: String,
    params: Value,
) -> Result<Value, RequestError> {
    let name = method.clone();
    caught(&name, async move { request(&app, &method, params).await }).await
}

/// `work` on its own task: its answer, or, when it panics, an error naming the request and what went wrong.
async fn caught(
    method: &str,
    work: impl std::future::Future<Output = Result<Value, RequestError>> + Send + 'static,
) -> Result<Value, RequestError> {
    match tokio::spawn(work).await {
        Ok(answer) => answer,
        Err(e) => {
            let what = if e.is_panic() {
                let payload = e.into_panic();
                payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_else(|| "it stopped unexpectedly".to_owned())
            } else {
                "it was stopped".to_owned()
            };
            let name = otaq_core::naming::PRODUCT_NAME;
            Err(RequestError::plain(format!(
                "{name} couldn\u{2019}t answer {method}: {what}. This is a bug in {name}; please report it."
            )))
        }
    }
}

/// The answer to a method no area knows.
pub fn unknown(method: &str) -> RequestError {
    RequestError::plain(format!("unknown request: {method}"))
}

/// A handler's answer as the page receives it.
pub fn reply(value: &impl Serialize) -> Result<Value, RequestError> {
    serde_json::to_value(value).map_err(|e| RequestError::plain(e.to_string()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::service::testing::{Harness, connected};

    /// A handler that panics still answers the page, with an error that says so, instead of leaving it waiting.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_handler_that_panics_answers_with_an_error() {
        let answer = caught("flow_board.view", async {
            let stages: Vec<u32> = Vec::new();
            let at = stages.len() + 2;
            Ok(json!(stages[at..].len()))
        })
        .await;
        let e = answer.unwrap_err();
        assert!(
            e.message.starts_with(&format!(
                "{} couldn\u{2019}t answer flow_board.view: ",
                otaq_core::naming::PRODUCT_NAME
            )),
            "{}",
            e.message
        );
        assert!(e.message.contains("out of range"), "{}", e.message);

        let fine = caught("service.status", async { Ok(json!(1)) }).await;
        assert_eq!(fine.unwrap(), json!(1));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_table_dispatches_by_method_name_to_the_real_service() {
        let h = Harness::new(None);
        h.wait_for("connected", connected).await;

        let connection = request(&h.app, "service.connection", Value::Null)
            .await
            .unwrap();
        assert_eq!(connection["state"], "connected");
        assert_eq!(connection["compatibility"], "same");

        let status = request(&h.app, "service.status", Value::Null)
            .await
            .unwrap();
        assert_eq!(status["pid"], std::process::id());
        assert_eq!(status["build_id"], connection["build_id"]);

        for method in ["board.nothing", "service.nothing", "service", ""] {
            assert_eq!(
                request(&h.app, method, json!({})).await,
                Err(unknown(method)),
                "{method:?}"
            );
        }
        assert_eq!(
            unknown("board.nothing"),
            RequestError::plain("unknown request: board.nothing")
        );
        h.service.stop_all().await;
    }
}
