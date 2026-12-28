//! State that lives only while a dialog, menu or picker is open.
//!
//! `Shell::dismiss` replaces the whole value, so a new dialog's state is cleared with the
//! rest instead of by a line someone has to remember. Dropping it cancels the work it started.

use super::*;

#[derive(Default)]
pub(super) struct DialogState {
    /// The repository row whose Desktop context menu is open, and where it opened.
    pub(super) repository_target: Option<Registration>,
    pub(super) target_inspection: Option<Arc<desktop_core::Inspection>>,
    pub(super) target_task: Option<Task<()>>,
    pub(super) sync_preferences: Option<desktop_core::SyncPreferences>,
    pub(super) repository_menu: Option<((&'static str, usize), gpui::Point<gpui::Pixels>)>,
    pub(super) credential_dialog: Option<super::credentials::CredentialDialog>,
    /// The branch-foldout row whose extra actions are shown.
    pub(super) toolbar_branch_menu: bool,
    pub(super) expanded_reference: Option<String>,
    /// Desktop's Add menu beside the repository filter is open.
    pub(super) add_repository_menu: bool,
    pub(super) tutorial_identity_review: Option<(RepositoryId, String)>,
    pub(super) git_options: Option<super::git_options::GitOptions>,
    pub(super) reference_draft: Option<super::reference_dialog::ReferenceDraft>,
    pub(super) initial_branch_task: Option<Task<()>>,
    pub(super) author_draft: Option<Result<super::repository_settings::AuthorDraft, String>>,
    pub(super) origin_draft: Option<(String, Entity<InputState>, Subscription)>,
    pub(super) suppress_prompt: bool,
    pub(super) advanced_repository: bool,
    pub(super) template_menu: Option<bool>,
    pub(super) ignore_template: usize,
    pub(super) license_template: usize,
    pub(super) inferred_destination: String,
    pub(super) enterprise_server: Option<Entity<InputState>>,
    pub(super) device_client: Option<Entity<InputState>>,
    pub(super) private_clone:
        Option<(desktop_core::GitHubAccount, desktop_core::GitHubCloneTarget)>,
    pub(super) other_clone_input: String,
    pub(super) github: Option<super::github::PullRequests>,
    pub(super) worktree_list: Option<Result<Vec<desktop_core::WorktreeEntry>, String>>,
    pub(super) worktree_task: Option<Task<()>>,
    pub(super) worktree_parent: std::path::PathBuf,
    pub(super) existing_branch: Option<desktop_core::Reference>,
    pub(super) rename_worktree: bool,
    pub(super) worktree_choice: Option<desktop_core::WorktreeEntry>,
    pub(super) reorder_index: usize,
    pub(super) cherry_new: bool,
    pub(super) cherry_choice: Option<desktop_core::Reference>,
    pub(super) cherry_parent: Option<ObjectId>,
    pub(super) history_destination: Option<super::operations::HistoryDestination>,
    pub(super) row_menu: Option<super::inspection::RowMenu>,
    pub(super) local_confirmation: Option<(Registration, LocalRequest, String)>,
    pub(super) assisted_consent: Option<super::assisted::AssistedConsent>,
    pub(super) copilot_suggestion: Option<super::suggestions::SuggestionPanel>,
    pub(super) assisted_cancel: Option<CancelToken>,
    pub(super) ai_editor: Option<super::ai_commands::AiEditor>,
    pub(super) ai_command: Option<super::ai_commands::AiCommandPanel>,
    pub(super) stash_listing: Option<super::local::StashListing>,
    pub(super) remote_inventory: Option<Result<desktop_core::RemoteInventory, String>>,
    pub(super) pending_tags: Option<Result<(String, Vec<desktop_core::PendingTag>), String>>,
    pub(super) remote_editor: Option<super::remotes::RemoteEditor>,
    pub(super) remote_task: Option<(Task<()>, CancelToken)>,
    pub(super) recovery_review: Option<Result<desktop_core::RecoveryReview, String>>,
    pub(super) identity_settings: Option<Result<desktop_core::CommitIdentity, String>>,
    /// The branch chosen in the merge, squash or rebase dialog, with its comparison.
    pub(super) merge_choice: Option<super::operations::MergeChoice>,
    /// The merge dialog's operation menu (Desktop's DropdownSelectButton) is open.
    pub(super) merge_options_open: bool,
}

impl Drop for DialogState {
    fn drop(&mut self) {
        if let Some(dialog) = &self.credential_dialog {
            dialog.cancel.cancel();
        }
        if let Some(cancel) = &self.assisted_cancel {
            cancel.cancel();
        }
        if let Some((_, cancel)) = &self.remote_task {
            cancel.cancel();
        }
    }
}
