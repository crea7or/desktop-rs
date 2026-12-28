//! The menu and keyboard dispatch the same reviewed branch operations.
use super::*;
use desktop_core::{GitHubPage, LocalAction};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BranchCommand {
    New,
    Rename,
    Delete,
    Discard,
    Stash,
    Update,
    Compare,
    Merge,
    Squash,
    Rebase,
    CompareWeb,
    ViewWeb,
    Preview,
    CreatePull,
}

impl Shell {
    pub(super) fn current_branch_stash(&self) -> Option<&desktop_core::StashEntry> {
        let inspection = self.inspection()?;
        let branch = inspection.status.branch.as_ref()?;
        inspection.stashes.iter().find(|stash| {
            stash
                .native_origin
                .as_ref()
                .or(stash.desktop_marker.as_ref())
                == Some(branch)
        })
    }

    pub(super) fn stash_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let detail = if let Some(stash) = self.current_branch_stash() {
            format!(
                "Replace the stashed changes shown on this branch? The previous stash {} will remain available in Stashes. The new stash includes all changes and untracked files.",
                stash.id.short()
            )
        } else {
            "Stash all changes, including untracked files. Existing stashes will be kept.".into()
        };
        self.confirm_local(
            LocalAction::Stash {
                include_untracked: true,
            },
            detail,
            window,
            cx,
        );
    }

    pub(super) fn update_target(&self) -> Option<desktop_core::Reference> {
        let inspection = self.inspection()?;
        let default = desktop_core::default_branch(&inspection.refs)?;
        inspection.refs.iter().find(|r| r.name == default).cloned()
    }

    pub(super) fn branch_command_label(&self, command: BranchCommand) -> String {
        use BranchCommand::*;
        match command {
            New => "New branch…",
            Rename => "Rename…",
            Delete => "Delete…",
            Discard => "Discard all changes…",
            Stash if self.current_branch_stash().is_some() => "Stash all changes…",
            Stash => "Stash all changes",
            Update => {
                return self.update_target().map_or_else(
                    || "Update from default branch".into(),
                    |r| {
                        format!(
                            "Update from {}",
                            r.name
                                .trim_start_matches("refs/heads/")
                                .trim_start_matches("refs/remotes/")
                        )
                    },
                );
            }
            Compare => "Compare to branch",
            Merge => "Merge into current branch…",
            Squash => "Squash and merge into current branch…",
            Rebase => "Rebase current branch…",
            CompareWeb => "Compare on GitHub",
            ViewWeb => "View branch on GitHub",
            Preview => "Preview pull request",
            CreatePull => "Create pull request",
        }
        .into()
    }

    pub(super) fn can_run_branch(&self, command: BranchCommand) -> bool {
        use BranchCommand::*;
        let Some(inspection) = self.inspection() else {
            return false;
        };
        if !self.activity().admits_commands(false) {
            return false;
        }
        let status = &inspection.status;
        let ready = inspection.operation.is_none() && status.head.is_some();
        let attached = ready && status.branch.is_some();
        let hosted = attached && self.github_page_available() && status.upstream.is_some();
        match command {
            New => ready,
            Rename | Merge | Squash => attached,
            Delete | Update => {
                attached
                    && self.update_target().is_some_and(|r| {
                        r.name
                            .strip_prefix("refs/heads/")
                            .is_some_and(|name| Some(name) != status.branch.as_deref())
                            && (command != Delete
                                || (r.worktree.is_none() && status.changes.is_empty()))
                    })
            }
            Discard => {
                cfg!(windows) && inspection.operation.is_none() && !status.changes.is_empty()
            }
            Stash => attached && !status.changes.is_empty(),
            Rebase => attached,
            Compare => status.head.is_some(),
            CompareWeb => hosted && self.update_target().is_some(),
            ViewWeb => hosted,
            CreatePull => attached && self.github_page_available(),
            Preview => attached && self.github_page_available(),
        }
    }

    pub(super) fn run_branch(
        &mut self,
        command: BranchCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use BranchCommand::*;
        if !self.can_run_branch(command) {
            return;
        }
        if matches!(self.overlay, Some(Overlay::Menu | Overlay::Branches)) {
            self.dismiss(window, cx);
        }
        let Some(inspection) = self.inspection() else {
            return;
        };
        match command {
            New => self.open_reference_dialog(Overlay::CreateBranch, None, window, cx),
            Rename => self.open_reference_dialog(Overlay::RenameBranch, None, window, cx),
            Delete => {
                let Some(target) = self.update_target() else {
                    return;
                };
                let Some(name) = inspection.status.branch.as_deref() else {
                    return;
                };
                let Some(branch) = inspection
                    .refs
                    .iter()
                    .find(|r| r.name.strip_prefix("refs/heads/") == Some(name))
                    .cloned()
                else {
                    return;
                };
                let detail = format!(
                    "Switch to {} and delete the merged local branch {name}? The remote branch will be kept.",
                    target.name.trim_start_matches("refs/heads/")
                );
                self.confirm_local(
                    LocalAction::DeleteCurrentBranch { branch, target },
                    detail,
                    window,
                    cx,
                );
            }
            Discard => {
                let source = if inspection.status.changes.iter().any(Change::is_staged) {
                    desktop_core::DiscardSource::Head
                } else {
                    desktop_core::DiscardSource::Index
                };
                self.preview_discard_files(source, true, window, cx);
            }
            Stash => self.stash_all(window, cx),
            Update => {
                if let Some(target) = self.update_target() {
                    self.open(Overlay::MergeBranches, window, cx);
                    self.choose_merge_branch(&target.name, window, cx);
                }
            }
            Compare => {
                self.run(Command::History, window, cx);
                self.open(Overlay::CompareBranches, window, cx);
            }
            Merge => self.open_merge_picker(window, cx),
            Squash => self.open_squash_picker(window, cx),
            Rebase => self.open_rebase_picker(window, cx),
            ViewWeb | CompareWeb => {
                let Some(head) = inspection.status.branch.as_deref() else {
                    return;
                };
                if command == ViewWeb {
                    self.open_github_page(GitHubPage::Branch(head), cx);
                } else if let Some(target) = self.update_target() {
                    let base = target
                        .name
                        .trim_start_matches("refs/heads/")
                        .trim_start_matches("refs/remotes/origin/");
                    self.open_github_page(GitHubPage::Compare { base, head }, cx);
                }
            }
            CreatePull if inspection.status.upstream.is_none() => {
                self.notice = Some("Publish this branch before creating a pull request.".into());
                self.open(Overlay::SyncActions, window, cx);
            }
            Preview | CreatePull => self.author_pull_request(command == CreatePull, window, cx),
        }
    }
}
