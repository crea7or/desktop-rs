use super::*;
use desktop_core::{CreateWorktree, WorktreeEdit, WorktreeEditResult};

impl Shell {
    pub(super) fn worktree_label(&self) -> Option<String> {
        let inspection = self.inspection()?;
        if self.settings.value(Key::Worktrees) != Value::Toggle(true)
            && inspection.worktree.git_dir == inspection.worktree.common_dir
            && !inspection.refs.iter().any(|reference| {
                reference.worktree.is_some()
                    && reference.name.strip_prefix("refs/heads/")
                        != inspection.status.branch.as_deref()
            })
        {
            return None;
        }
        Some(
            inspection
                .worktree
                .root
                .file_name()?
                .to_string_lossy()
                .into_owned(),
        )
    }

    pub(super) fn new_worktree_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.local_optional
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.open(Overlay::CreateWorktree, window, cx);
        self.dialog.existing_branch = None;
        let parent = self.default_repository_folder();
        self.dialog.worktree_parent = parent.clone().into();
        self.dialog.inferred_destination = parent.clone();
        self.search
            .update(cx, |input, cx| input.set_value(parent, window, cx));
    }

    pub(super) fn infer_worktree_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.search.read(cx).value();
        if current.as_ref() != self.dialog.inferred_destination {
            return;
        }
        let typed = self.local_optional.read(cx).value();
        let name = self
            .dialog
            .existing_branch
            .as_ref()
            .map_or(typed.trim(), |r| r.name.as_str())
            .rsplit('/')
            .next()
            .unwrap_or_default();
        let mut path = self.dialog.worktree_parent.clone();
        if desktop_core::valid_clone_folder_name(name) {
            path.push(name);
        }
        let value = path.to_string_lossy().into_owned();
        self.dialog.inferred_destination = value.clone();
        self.search
            .update(cx, |field, cx| field.set_value(value, window, cx));
    }

    pub(super) fn worktree_at_branch(
        &mut self,
        branch: desktop_core::Reference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_worktree_dialog(window, cx);
        self.dialog.existing_branch = Some(branch);
        self.infer_worktree_path(window, cx);
        cx.notify();
    }

    pub(super) fn open_worktrees(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(registration) = self.active.and_then(|id| self.registration(id)).cloned() else {
            return;
        };
        let access = &self.services.repositories;
        let service = access.service.clone();
        self.open(Overlay::Worktrees, window, cx);
        self.dialog.worktree_list = None;
        let worker = cx.background_spawn(async move {
            let id = registration.id;
            (
                id,
                service.worktrees(&registration, &CancelToken::default()),
            )
        });
        self.dialog.worktree_task = Some(cx.spawn_in(window, async move |weak, cx| {
            let (id, result) = worker.await;
            let _ = weak.update_in(cx, |shell, _, cx| {
                if shell.overlay == Some(Overlay::Worktrees) && shell.active == Some(id) {
                    shell.dialog.worktree_task.take();
                    shell.dialog.worktree_list = Some(result.map_err(String::from));
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn worktree_list_view(
        &self,
        colors: Palette,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let panel = div().flex().flex_col().gap_2();
        let Some(result) = &self.dialog.worktree_list else {
            return panel
                .child(crate::controls::loading(
                    "worktrees-loading",
                    "Reading linked worktrees…",
                    colors,
                ))
                .into_any_element();
        };
        let entries = match result {
            Ok(entries) => entries,
            Err(message) => {
                return panel
                    .child(status("worktrees-error", message.clone(), true, colors))
                    .into_any_element();
            }
        };
        let can_create = self.inspection().is_some_and(|inspection| {
            inspection.operation.is_none() && inspection.status.head.is_some()
        });
        let query = self.search.read(cx).value().trim().to_lowercase();
        panel
            .child(crate::controls::text_input(&self.search, colors).aria_label("Filter worktrees"))
            .child(
                div()
                    .id("linked-worktree-list")
                    .role(Role::List)
                    .aria_label("Repository worktrees")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(
                        entries
                            .iter()
                            .enumerate()
                            .filter(|(_, entry)| {
                                query.is_empty()
                                    || entry.path.to_string_lossy().to_lowercase().contains(&query)
                                    || entry
                                        .branch
                                        .as_ref()
                                        .is_some_and(|b| b.to_lowercase().contains(&query))
                            })
                            .map(|(index, entry)| {
                                let title = entry.branch.clone().unwrap_or_else(|| {
                                    entry.head.as_ref().map_or("No commit".into(), |head| {
                                        format!("Detached · {}", head.short())
                                    })
                                });
                                let folder = entry.path.clone();
                                let renaming = entry.clone();
                                let moving = entry.clone();
                                let path = entry.path.to_string_lossy().to_string();
                                let name = entry
                                    .path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_string();
                                let removing = entry.clone();
                                let editable = entry.available
                                    && !entry.locked
                                    && !entry.main
                                    && !entry.current
                                    && self
                                        .inspection()
                                        .is_some_and(|inspection| inspection.operation.is_none());
                                let mut details = vec![if entry.main {
                                    "Main worktree"
                                } else {
                                    "Linked worktree"
                                }];
                                if entry.locked {
                                    details.push("Locked");
                                }
                                if !entry.available {
                                    details.push("Unavailable");
                                }
                                if entry.current {
                                    details.push("Current");
                                }
                                div()
                                    .flex()
                                    .flex_col()
                                    .p_2()
                                    .rounded_sm()
                                    .bg(colors.background)
                                    .child(
                                        button(
                                            ("open-worktree-entry", index),
                                            title,
                                            entry.available && !entry.current,
                                            colors,
                                            cx.listener(move |this, _, window, cx| {
                                                this.dismiss(window, cx);
                                                this.open_folder(
                                                    RepositoryFolder::Dropped(folder.clone()),
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .role(Role::ListItem)
                                        .aria_selected(entry.current)
                                        .aria_description(entry.path.to_string_lossy().into_owned())
                                        .truncate(),
                                    )
                                    .child(
                                        div()
                                            .type_small()
                                            .text_color(colors.muted)
                                            .truncate()
                                            .child(entry.path.to_string_lossy().into_owned()),
                                    )
                                    .child(
                                        div()
                                            .type_small()
                                            .text_color(colors.muted)
                                            .child(details.join(" · ")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap_1()
                                            .child(button(
                                                ("copy-worktree-name", index),
                                                "Copy worktree name",
                                                true,
                                                colors,
                                                cx.listener(move |_, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(
                                                            name.clone(),
                                                        ),
                                                    )
                                                }),
                                            ))
                                            .child(button(
                                                ("copy-worktree-path", index),
                                                "Copy worktree path",
                                                true,
                                                colors,
                                                cx.listener(move |_, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(
                                                            path.clone(),
                                                        ),
                                                    )
                                                }),
                                            )),
                                    )
                                    .when(editable, |row| {
                                        row.child(
                                            div()
                                                .flex()
                                                .gap_1()
                                                .pt_1()
                                                .child(button(
                                                    ("rename-worktree", index),
                                                    "Rename…",
                                                    true,
                                                    colors,
                                                    cx.listener(move |this, _, window, cx| {
                                                        this.dialog.rename_worktree = true;
                                                        this.dialog.worktree_choice =
                                                            Some(renaming.clone());
                                                        this.open(
                                                            Overlay::MoveWorktree,
                                                            window,
                                                            cx,
                                                        );
                                                        this.search.update(cx, |input, cx| {
                                                            input.set_value(
                                                                renaming
                                                                    .path
                                                                    .file_name()
                                                                    .unwrap_or_default()
                                                                    .to_string_lossy()
                                                                    .into_owned(),
                                                                window,
                                                                cx,
                                                            )
                                                        });
                                                    }),
                                                ))
                                                .child(
                                                    button(
                                                        ("move-worktree-entry", index),
                                                        "Move…",
                                                        true,
                                                        colors,
                                                        cx.listener(move |this, _, window, cx| {
                                                            this.dialog.worktree_choice =
                                                                Some(moving.clone());
                                                            this.dialog.rename_worktree = false;
                                                            this.open(
                                                                Overlay::MoveWorktree,
                                                                window,
                                                                cx,
                                                            );
                                                            this.search.update(cx, |input, cx| {
                                                                input.set_value(
                                                                    moving
                                                                        .path
                                                                        .to_string_lossy()
                                                                        .into_owned(),
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                        }),
                                                    )
                                                    .aria_description(
                                                        entry.path.to_string_lossy().into_owned(),
                                                    ),
                                                )
                                                .child(
                                                    button(
                                                        ("remove-worktree-entry", index),
                                                        "Remove…",
                                                        true,
                                                        colors,
                                                        cx.listener(move |this, _, window, cx| {
                                                            this.dialog.worktree_choice =
                                                                Some(removing.clone());
                                                            this.open(
                                                                Overlay::RemoveWorktree,
                                                                window,
                                                                cx,
                                                            );
                                                            // Only a clean, branch-backed secondary checkout may skip this prompt.
                                                            // Git rechecks its HEAD, index, operation and ignored files under the lease.
                                                            if this
                                                                .settings
                                                                .value(Key::PromptWorktreeRemoval)
                                                                == Value::Toggle(false)
                                                                && removing.branch.is_some()
                                                                && removing.head.is_some()
                                                            {
                                                                this.edit_linked_worktree(
                                                                    window, cx,
                                                                );
                                                            }
                                                        }),
                                                    )
                                                    .aria_description(
                                                        entry.path.to_string_lossy().into_owned(),
                                                    ),
                                                ),
                                        )
                                    })
                            }),
                    ),
            )
            .child(button(
                "create-worktree-menu",
                "New worktree…",
                can_create,
                colors,
                cx.listener(|this, _, window, cx| {
                    this.new_worktree_dialog(window, cx);
                }),
            ))
            .into_any_element()
    }

    pub(super) fn edit_worktree_view(
        &self,
        colors: Palette,
        _cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let Some(entry) = self.dialog.worktree_choice.as_ref() else {
            return div().into_any_element();
        };
        let moving = self.overlay == Some(Overlay::MoveWorktree);
        div().flex().flex_col().gap_2()
            .child(text!(entry.path.to_string_lossy().into_owned()))
            .when(moving, |panel| panel.child(crate::controls::field(if self.dialog.rename_worktree{"Name"}else{"New folder path"}, colors).child(crate::controls::text_input(&self.search, colors).aria_label("New worktree location"))))
            .when(!moving, |panel| panel.child(text!("Remove the linked checkout and its saved repository entry. Its branch remains in Git.")))
            .into_any_element()
    }

    pub(super) fn edit_linked_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.activity().busy() || self.search.read(cx).is_composing() {
            return;
        }
        let edit = match self.overlay {
            Some(Overlay::MoveWorktree) => {
                let input = self.search.read(cx).value();
                let name = input.trim();
                if self.dialog.rename_worktree {
                    if !desktop_core::valid_clone_folder_name(name) || name.contains(['/', '\\']) {
                        self.notice = Some("Enter a single folder name.".into());
                        cx.notify();
                        return;
                    }
                    let Some(entry) = &self.dialog.worktree_choice else {
                        return;
                    };
                    WorktreeEdit::Move(entry.path.with_file_name(name))
                } else {
                    WorktreeEdit::Move(name.into())
                }
            }
            Some(Overlay::RemoveWorktree) => WorktreeEdit::Remove,
            _ => return,
        };
        let Some(entry) = self.dialog.worktree_choice.clone() else {
            return;
        };
        let Some(registration) = self.active.and_then(|id| self.registration(id)).cloned() else {
            return;
        };
        let access = &self.services.repositories;
        let service = access.service.clone();
        self.dismiss(window, cx);
        self.notice = Some("Updating the linked worktree…".into());
        let worker = cx.background_spawn(async move {
            service.edit_worktree(&registration, &entry, edit, &CancelToken::default())
        });
        self.local_task = Some(cx.spawn_in(window, async move |weak, cx| {
            let result = worker.await;
            let _ = weak.update_in(cx, |shell, window, cx| {
                shell.local_task.take();
                let message = match result {
                    Ok(WorktreeEditResult::Moved(registration)) => {
                        if let Some(registration) = registration {
                            shell.remember_registration(registration);
                        }
                        "Linked worktree moved.".into()
                    }
                    Ok(WorktreeEditResult::Removed(id)) => {
                        if let Some(id) = id {
                            shell
                                .services
                                .repositories
                                .registrations
                                .retain(|registration| registration.id != id);
                            shell.unavailable_repositories.remove(&id);
                        }
                        "Linked worktree removed. Its branch remains in Git.".into()
                    }
                    Err(error) => error.message.into(),
                };
                shell.notice = Some(message);
                shell.open_worktrees(window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn create_worktree_view(
        &self,
        colors: Palette,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let head = self
            .dialog_inspection()
            .and_then(|inspection| inspection.status.head.as_ref());
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(crate::controls::radio(
                "new-worktree-branch",
                "Create a new branch",
                self.dialog.existing_branch.is_none(),
                true,
                colors,
                cx.listener(|this, _, window, cx| {
                    this.dialog.existing_branch = None;
                    this.infer_worktree_path(window, cx);
                    cx.notify();
                }),
            ))
            .children(
                self.dialog_inspection()
                    .into_iter()
                    .flat_map(|i| i.refs.iter())
                    .filter(|r| {
                        r.worktree.is_none()
                            && r.symbolic_target.is_none()
                            && (r.name.starts_with("refs/heads/")
                                || r.name.starts_with("refs/remotes/"))
                    })
                    .enumerate()
                    .map(|(index, r)| {
                        let branch = r.clone();
                        crate::controls::radio(
                            ("existing-worktree-branch", index),
                            format!(
                                "Use {}",
                                r.name
                                    .trim_start_matches("refs/heads/")
                                    .trim_start_matches("refs/remotes/")
                            ),
                            self.dialog.existing_branch.as_ref() == Some(r),
                            true,
                            colors,
                            cx.listener(move |this, _, window, cx| {
                                this.dialog.existing_branch = Some(branch.clone());
                                this.infer_worktree_path(window, cx);
                                cx.notify();
                            }),
                        )
                    }),
            )
            .when_some(
                head.filter(|_| self.dialog.existing_branch.is_none()),
                |panel, head| panel.child(text!(format!("Start a new branch at {}", head.short()))),
            )
            .child(
                crate::controls::field("New folder path", colors)
                    .child(
                        crate::controls::text_input(&self.search, colors)
                            .aria_label("New worktree folder path"),
                    )
                    .child(button(
                        "choose-worktree-parent",
                        "Choose parent…",
                        true,
                        colors,
                        cx.listener(|this, _, window, cx| this.choose_create_parent(window, cx)),
                    )),
            )
            .when(self.dialog.existing_branch.is_none(), |form| {
                form.child(
                    crate::controls::field("New branch name", colors).child(
                        crate::controls::text_input(&self.local_optional, colors)
                            .aria_label("New worktree branch name"),
                    ),
                )
            })
            .into_any_element()
    }

    pub(super) fn create_linked_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay != Some(Overlay::CreateWorktree)
            || self.activity().busy()
            || self.search.read(cx).is_composing()
            || self.local_optional.read(cx).is_composing()
        {
            return;
        }
        let Some(base) = self
            .dialog_inspection()
            .and_then(|inspection| inspection.status.head.clone())
        else {
            return;
        };
        let Some(registration) = self.dialog_repository().cloned() else {
            return;
        };
        let access = &self.services.repositories;
        let service = access.service.clone();
        let request = CreateWorktree {
            path: self.search.read(cx).value().trim().into(),
            existing: self.dialog.existing_branch.clone(),
            branch: self
                .dialog
                .existing_branch
                .as_ref()
                .map(|r| {
                    r.name
                        .strip_prefix("refs/heads/")
                        .or_else(|| {
                            r.name
                                .strip_prefix("refs/remotes/")?
                                .split_once('/')
                                .map(|(_, branch)| branch)
                        })
                        .unwrap_or_default()
                        .to_owned()
                })
                .unwrap_or_else(|| self.local_optional.read(cx).value().trim().to_owned()),
            base,
        };
        self.dismiss(window, cx);
        self.notice = Some("Creating the linked worktree…".into());
        let worker = cx.background_spawn(async move {
            service.create_worktree(&registration, request, &CancelToken::default())
        });
        self.local_task = Some(cx.spawn_in(window, async move |weak, cx| {
            let result = worker.await;
            let _ = weak.update_in(cx, |shell, window, cx| {
                shell.local_task.take();
                match result {
                    Ok(path) => {
                        shell.notice = None;
                        shell.open_folder(RepositoryFolder::Dropped(path), window, cx);
                    }
                    Err(error) => shell.notify_error(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
