//! Name-only dialogs keep the reviewed commit separate from editable text.
use super::*;
use desktop_core::LocalAction;

pub(super) struct ReferenceDraft {
    pub(super) token: Arc<()>,
    repository: RepositoryId,
    commit: ObjectId,
    branch: Option<desktop_core::Reference>,
    bases: Vec<desktop_core::Reference>,
}

pub(super) fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value != "HEAD"
        && !value.starts_with("refs/")
        && value != "@"
        && !value.starts_with('-')
        && !value.ends_with('.')
        && !value.contains("..")
        && !value.contains("@{")
        && !value
            .chars()
            .any(|c| c.is_ascii_control() || " ~^:?*[\\".contains(c))
        && value.split('/').all(|part| {
            !part.is_empty()
                && part.len() <= 255
                && !part.starts_with('.')
                && !part.ends_with(".lock")
        })
}

impl Shell {
    pub(super) fn rename_reference(
        &mut self,
        branch: desktop_core::Reference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repository) = self.active else {
            return;
        };
        let Some(name) = branch.name.strip_prefix("refs/heads/").map(str::to_owned) else {
            return;
        };
        if !self.inspection().is_some_and(|i| {
            i.operation.is_none()
                && i.refs.contains(&branch)
                && (branch.worktree.is_none() || i.status.branch.as_ref() == Some(&name))
        }) {
            return;
        }
        self.open(Overlay::RenameBranch, window, cx);
        self.dialog.reference_draft = Some(ReferenceDraft {
            token: Arc::new(()),
            repository,
            commit: branch.object.clone(),
            branch: Some(branch),
            bases: Vec::new(),
        });
        self.search
            .update(cx, |field, cx| field.set_value(name, window, cx));
        window.focus(&self.search.focus_handle(cx), cx);
    }

    pub(super) fn open_reference_dialog(
        &mut self,
        overlay: Overlay,
        at: Option<ObjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(repository), Some(inspection)) = (self.active, self.inspection()) else {
            return;
        };
        if self.activity().busy() || inspection.operation.is_some() {
            return;
        }
        let mut bases = Vec::new();
        if overlay == Overlay::CreateBranch && at.is_none() {
            if let Some(default) = desktop_core::default_branch(&inspection.refs)
                && let Some(base) = inspection.refs.iter().find(|r| r.name == default)
            {
                bases.push(base.clone());
            }
            if let Some(current) = inspection.status.branch.as_deref()
                && let Some(base) = inspection
                    .refs
                    .iter()
                    .find(|r| r.name.strip_prefix("refs/heads/") == Some(current))
                && !bases.contains(base)
            {
                bases.push(base.clone());
            }
        }
        let Some(commit) = at
            .or_else(|| bases.first().map(|base| base.object.clone()))
            .or_else(|| inspection.status.head.clone())
        else {
            return;
        };
        let branch = if overlay == Overlay::RenameBranch {
            let Some(name) = inspection.status.branch.as_deref() else {
                return;
            };
            let Some(reference) = inspection
                .refs
                .iter()
                .find(|r| r.name.strip_prefix("refs/heads/") == Some(name))
            else {
                return;
            };
            Some(reference.clone())
        } else {
            bases.first().cloned()
        };
        let initial = if overlay == Overlay::RenameBranch {
            branch
                .as_ref()
                .and_then(|r| r.name.strip_prefix("refs/heads/"))
                .unwrap_or_default()
                .to_owned()
        } else if overlay == Overlay::CreateBranch && self.overlay == Some(Overlay::Branches) {
            self.search.read(cx).value().to_string()
        } else {
            String::new()
        };
        self.open(overlay, window, cx);
        self.dialog.reference_draft = Some(ReferenceDraft {
            token: Arc::new(()),
            repository,
            commit,
            branch,
            bases,
        });
        self.search
            .update(cx, |field, cx| field.set_value(initial, window, cx));
        window.focus(&self.search.focus_handle(cx), cx);
    }

    pub(super) fn reference_error(&self, cx: &App) -> Option<String> {
        let draft = self.dialog.reference_draft.as_ref()?;
        let inspection = self.inspection()?;
        if self.active != Some(draft.repository) || inspection.operation.is_some() {
            return Some("The repository changed. Reopen this dialog.".into());
        }
        let value = self.search.read(cx).value();
        let normalized = value.trim().replace(' ', "-");
        let name = if self.overlay == Some(Overlay::CreateBranch) {
            normalized.as_str()
        } else {
            value.trim()
        };
        if name.is_empty() {
            return None;
        }
        if !valid_name(name) {
            return Some("Enter a valid Git name.".into());
        }
        let (prefix, kind) = if self.overlay == Some(Overlay::CreateTag) {
            ("refs/tags/", "tag")
        } else {
            ("refs/heads/", "branch")
        };
        if inspection.refs.iter().any(|r| {
            r.name.strip_prefix(prefix).is_some_and(|existing| {
                existing.eq_ignore_ascii_case(name)
                    || existing
                        .strip_prefix(name)
                        .is_some_and(|suffix| suffix.starts_with('/'))
                    || name
                        .strip_prefix(existing)
                        .is_some_and(|suffix| suffix.starts_with('/'))
            })
        }) {
            return Some(format!(
                "A {kind} named ‘{name}’ already exists or conflicts with an existing name."
            ));
        }
        None
    }

    pub(super) fn reference_dialog(&self, colors: Palette, cx: &Context<Self>) -> gpui::AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                crate::controls::field("Name", colors)
                    .child(crate::controls::text_input(&self.search, colors).aria_label("Name")),
            )
            .when_some(self.reference_error(cx), |panel, error| {
                panel.child(div().text_color(colors.alert).child(text!(error)))
            })
            .when(self.overlay == Some(Overlay::CreateBranch), |panel| {
                let input = self.search.read(cx).value();
                panel
                    .when(input.trim().contains(' '), |panel| {
                        panel.child(text!(format!(
                            "Branch name: {}",
                            input.trim().replace(' ', "-")
                        )))
                    })
                    .when_some(self.dialog.reference_draft.as_ref(), |panel, draft| {
                        if draft.bases.len() < 2 {
                            return panel.child(text!(format!("The new branch will start at {}.", draft.commit.short())));
                        }
                        let default = self.update_target();
                        panel.child(text!("Create branch based on…")).child(
                            div().flex().flex_col().border_1().border_color(colors.border).rounded(px(5.))
                            .children(draft.bases.iter().enumerate().map(|(index, reference)| {
                                let base = reference.clone();
                                let name = reference.name.trim_start_matches("refs/heads/").trim_start_matches("refs/remotes/").to_owned();
                                let explanation = if default.as_ref() == Some(reference) {
                                    "The default branch in your repository. Pick this to start on something new that’s not dependent on your current branch."
                                } else {
                                    "The currently checked out branch. Pick this if you need to build on work done on this branch."
                                };
                                let selected = draft.branch.as_ref() == Some(reference);
                                crate::controls::plain_button_frame(("branch-base",index), format!("{name}. {explanation}"), true, colors, cx.listener(move |shell, _, _, cx| {
                                        if let Some(draft) = &mut shell.dialog.reference_draft {
                                            draft.commit = base.object.clone();
                                            draft.branch = Some(base.clone());
                                            cx.notify();
                                        }
                                    }))
                                    .role(gpui::Role::RadioButton).aria_selected(selected)
                                    .aria_toggled(if selected {gpui::Toggled::True} else {gpui::Toggled::False})
                                    .flex_col().items_start().whitespace_normal().px(px(15.)).py(px(10.))
                                    .border_0().bg(gpui::transparent_black()).rounded(px(0.))
                                    .when(index != 0,|row|row.border_t_1().border_color(colors.border))
                                    .child(div().flex().items_center().gap_3().type_strong()
                                        .child(crate::controls::radio_circle(selected, colors)).child(text!(name)))
                                    .child(div().w_full().pl(px(23.)).text_color(colors.muted).child(text!(explanation)))
                            })))
                    })
            })
            .when(self.overlay == Some(Overlay::RenameBranch), |panel| {
                panel.when_some(
                    self.dialog
                        .reference_draft
                        .as_ref()
                        .and_then(|d| d.branch.as_ref())
                        .and_then(|b| b.upstream.as_ref()),
                    |panel, remote| {
                        panel.child(text!(format!(
                            "The remote branch {remote} will keep its name."
                        )))
                    },
                )
            })
            .into_any_element()
    }

    pub(super) fn submit_reference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reference_error(cx).is_some()
            || self.activity().busy()
            || self.search.read(cx).is_composing()
        {
            return;
        }
        let Some(draft) = self.dialog.reference_draft.as_ref() else {
            return;
        };
        let name = self.search.read(cx).value().trim().to_owned();
        if name.is_empty() || self.active != Some(draft.repository) {
            return;
        }
        let (action, detail) = match self.overlay {
            Some(Overlay::CreateTag) => (
                LocalAction::CreateTag {
                    name: name.clone(),
                    commit: draft.commit.clone(),
                },
                format!("Create tag {name}."),
            ),
            Some(Overlay::CreateBranch) => (
                LocalAction::CreateAndSwitch {
                    name: name.replace(' ', "-"),
                    start: draft.commit.clone(),
                    base: draft.branch.clone(),
                },
                format!("Create branch {name}."),
            ),
            Some(Overlay::RenameBranch) => {
                let Some(branch) = draft.branch.clone() else {
                    return;
                };
                (
                    LocalAction::RenameBranch {
                        branch,
                        name: name.clone(),
                    },
                    format!("Rename branch to {name}."),
                )
            }
            _ => return,
        };
        self.confirm_local(action, detail, window, cx);
    }
}
