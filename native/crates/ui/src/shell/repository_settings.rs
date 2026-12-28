//! Desktop's Repository settings dialog (`app/src/ui/repository-settings`): a vertical tab bar
//! with Remote, Ignored files and Git config.

use super::*;
use crate::controls::Octicon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsTab {
    Remote,
    IgnoredFiles,
    GitConfig,
}

impl SettingsTab {
    const ALL: [Self; 3] = [Self::Remote, Self::IgnoredFiles, Self::GitConfig];

    fn label(self) -> &'static str {
        match self {
            Self::Remote => "Remote",
            Self::IgnoredFiles if cfg!(target_os = "macos") => "Ignored Files",
            Self::IgnoredFiles => "Ignored files",
            Self::GitConfig if cfg!(target_os = "macos") => "Git Config",
            Self::GitConfig => "Git config",
        }
    }

    fn icon(self) -> Octicon {
        match self {
            Self::Remote => Octicon::SERVER,
            Self::IgnoredFiles => Octicon::FILE,
            Self::GitConfig => Octicon::GIT_COMMIT,
        }
    }
}

/// The Ignored files tab: the editor, and the file as last read (`None` while reading).
pub(super) struct IgnoreEditor {
    pub editor: Entity<TextareaState>,
    pub original: Option<Result<Option<String>, String>>,
    pub task: Option<(Task<()>, CancelToken)>,
}

impl IgnoreEditor {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        Self {
            editor: cx.new(|cx| TextareaState::new(window, cx).rows(12)),
            original: None,
            task: None,
        }
    }
}

impl Shell {
    pub(super) fn dialog_inspection(&self) -> Option<&Arc<desktop_core::Inspection>> {
        let target = self.dialog_repository()?;
        if Some(target.id) == self.active {
            self.inspection()
        } else {
            self.dialog.target_inspection.as_ref()
        }
    }

    // Inspect a row independently. Loading it into the main session would also change
    // the draft, filters, active worktree and next startup selection.
    pub(super) fn open_row_dialog(
        &mut self,
        overlay: Overlay,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.dialog_repository().cloned() else {
            return;
        };
        if Some(target.id) != self.active && self.dialog.target_inspection.is_none() {
            let sessions = self.services.sessions.clone();
            let worker = cx.background_spawn(async move {
                let outcome = sessions.load(target.id, Some(&target), CancelToken::default());
                (target, outcome)
            });
            self.dialog.target_task = Some(cx.spawn_in(window, async move |weak, cx| {
                let (target, outcome) = worker.await;
                let _ = weak.update_in(cx, |shell,window,cx|{
                    if shell.overlay != Some(Overlay::Repositories) || shell.dialog_repository()!=Some(&target) {return;}
                    shell.dialog.target_task.take();
                    match outcome {
                        desktop_core::SessionOutcome::Ready(snapshot) if snapshot.inspection.is_some()=>{
                            shell.dialog.target_inspection = snapshot.inspection;
                            shell.open_row_dialog(overlay,window,cx);
                        }
                        _ => {shell.notice=Some("Could not inspect the selected repository. Check its location and try again.".into());}
                    }
                    cx.notify();
                });
            }));
            return;
        }
        if overlay == Overlay::Remotes {
            self.open_remotes(window, cx)
        } else {
            self.new_worktree_dialog(window, cx)
        }
    }

    fn select_settings_tab(
        &mut self,
        tab: SettingsTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_tab = tab;
        if tab == SettingsTab::IgnoredFiles && self.ignore.original.is_none() {
            self.read_ignore_file(window, cx);
        }
        cx.notify();
    }

    fn read_ignore_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(registration) = self.dialog_repository().cloned() else {
            return;
        };
        let access = &self.services.repositories;
        let service = access.service.clone();
        if let Some((_, cancel)) = self.ignore.task.take() {
            cancel.cancel();
        }
        self.ignore.original = None;
        let cancel = CancelToken::default();
        let worker_cancel = cancel.clone();
        let task = cx.spawn_in(window, async move |weak, cx| {
            let result = cx
                .background_spawn(async move { service.ignore_file(&registration, &worker_cancel) })
                .await;
            let _ = weak.update_in(cx, |shell, window, cx| {
                if let Ok(text) = &result {
                    let text = text.clone().unwrap_or_default();
                    shell
                        .ignore
                        .editor
                        .update(cx, |editor, cx| editor.set_value(text, window, cx));
                }
                shell.ignore.original = Some(result.map_err(String::from));
                shell.ignore.task.take();
                cx.notify();
            });
        });
        self.ignore.task = Some((task, cancel));
    }

    /// Whether the dialog's Save can write `.gitignore` now: the file was read and no read or
    /// save is running.
    pub(super) fn ignore_file_savable(&self) -> bool {
        matches!(self.ignore.original, Some(Ok(_))) && self.ignore.task.is_none()
    }

    /// Desktop's Save: writes `.gitignore`, then closes the dialog.
    pub(super) fn save_ignore_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(original)) = self.ignore.original.clone() else {
            return;
        };
        if self.ignore.task.is_some() {
            return;
        }
        let Some(registration) = self.dialog_repository().cloned() else {
            return;
        };
        let access = &self.services.repositories;
        let service = access.service.clone();
        let text = self.ignore.editor.read(cx).value().to_string();
        let original_exists = original.is_some();
        let saved = (!text.is_empty()).then(|| text.clone());
        let cancel = CancelToken::default();
        let worker_cancel = cancel.clone();
        let task = cx.spawn_in(window, async move |weak, cx| {
            let result = cx
                .background_spawn(async move {
                    service.save_ignore_file(
                        &registration,
                        original.as_deref(),
                        &text,
                        &worker_cancel,
                    )
                })
                .await;
            let _ = weak.update_in(cx, |shell, window, cx| {
                shell.ignore.task.take();
                match result {
                    Ok(()) => {
                        // The saved text is the file now; later saves compare against it.
                        shell.notice = Some(if saved.is_some(){"Saved .gitignore."}else if original_exists{"Removed .gitignore. A desktop-native-ignore recovery copy is in the Git directory."}else{"No ignore rules to save."}.into());
                        shell.ignore.original = Some(Ok(saved));
                        if shell.overlay == Some(Overlay::Remotes) {
                            shell.dismiss(window, cx);
                        }
                        shell.refresh(window, cx);
                    }
                    Err(message) => shell.notify_error(message),
                }
                cx.notify();
            });
        });
        self.ignore.task = Some((task, cancel));
        cx.notify();
    }

    pub(super) fn repository_settings_view(
        &self,
        colors: Palette,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let tabs = SettingsTab::ALL
            .into_iter()
            .enumerate()
            .map(|(index, tab)| {
                let selected = self.settings_tab == tab;
                let frame = crate::controls::plain_button_frame(
                    ("settings-tab", index),
                    tab.label(),
                    true,
                    colors,
                    cx.listener(move |this, _, window, cx| {
                        this.select_settings_tab(tab, window, cx)
                    }),
                );
                crate::controls::vertical_tab(frame, selected, tab.icon(), tab.label(), colors)
            });
        let content = match self.settings_tab {
            SettingsTab::Remote => self.origin_panel(colors, cx),
            SettingsTab::IgnoredFiles => self.ignored_files_view(colors),
            SettingsTab::GitConfig => self.author_panel(colors, cx),
        };
        div()
            .flex()
            .gap_4()
            .min_h(px(275.))
            .child(
                div()
                    .id("repository-settings-tabs")
                    .role(Role::TabList)
                    .aria_label("Repository settings")
                    .aria_orientation(gpui::Orientation::Vertical)
                    .flex_none()
                    .w(px(150.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(tabs),
            )
            .child(
                div()
                    .id("settings-tab-content")
                    .flex_1()
                    .min_w_0()
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .pl_4()
                    .border_l_1()
                    .border_color(colors.border)
                    .child(content),
            )
            .into_any_element()
    }

    fn ignored_files_view(&self, colors: Palette) -> gpui::AnyElement {
        let panel = div().flex().flex_col().gap_2();
        let panel = match &self.ignore.original {
            None => panel.child(crate::controls::loading(
                "ignore-loading",
                "Reading .gitignore…",
                colors,
            )),
            Some(Err(message)) => panel.child(status("ignore-error", message.clone(), true, colors)),
            Some(Ok(_)) => panel
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(text!("Editing"))
                        .child(crate::controls::ref_chip("ignore-file-name", ".gitignore", colors)),
                )
                .child(div().w_full().child(gpui::Text::new(
                            ElementId::from("ignore-description"),
                            SharedString::from("This file specifies intentionally untracked files that Git should ignore. Files already tracked by Git are not affected."),
                )))
                .child(crate::controls::link_button(
                    "ignore-learn-more",
                    "Learn more about gitignore files",
                    true,
                    colors,
                    |_, _, cx| cx.open_url("https://git-scm.com/docs/gitignore"),
                ))
                .child(crate::controls::text_area(&self.ignore.editor, colors).aria_label(".gitignore rules")),
        };
        panel.into_any_element()
    }
}

pub(super) struct AuthorDraft {
    previous: [Option<String>; 2],
    global: (String, String),
    local: bool,
    fields: [Entity<InputState>; 2],
    _changes: [Subscription; 2],
}

impl AuthorDraft {
    pub(super) fn new(
        previous: [Option<String>; 2],
        global: (String, String),
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let fields = std::array::from_fn(|i| {
            let initial = previous[i].clone().unwrap_or_else(|| {
                if i == 0 {
                    global.0.clone()
                } else {
                    global.1.clone()
                }
            });
            cx.new(|cx| InputState::new(window, cx).default_value(initial))
        });
        let changes = fields
            .each_ref()
            .map(|field| cx.subscribe(field, |_, _, _: &InputEvent, cx| cx.notify()));
        Self {
            local: previous.iter().any(Option::is_some),
            previous,
            global,
            fields,
            _changes: changes,
        }
    }
}

impl Shell {
    fn author_panel(&self, colors: Palette, cx: &Context<Self>) -> gpui::AnyElement {
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().type_strong().child(text!("Git config")));
        match &self.dialog.author_draft {
            None => panel = panel.child(text!("Reading Git configuration…")),
            Some(Err(error)) => panel = panel.child(text!(error.clone())),
            Some(Ok(draft)) => {
                panel = panel
                    .children(
                        [
                            (false, "Use my global Git config"),
                            (true, "Use a local Git config"),
                        ]
                        .map(|(local, label)| {
                            crate::controls::radio(
                                ("author-scope", local as usize),
                                label,
                                draft.local == local,
                                true,
                                colors,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(Ok(draft)) = &mut this.dialog.author_draft {
                                        draft.local = local;
                                    }
                                    cx.notify();
                                }),
                            )
                        }),
                    )
                    .when(!draft.local, |panel| {
                        panel.child(text!(format!("{} <{}>", draft.global.0, draft.global.1)))
                    })
                    .when(draft.local, |panel| {
                        panel.children(["Name", "Email"].into_iter().enumerate().map(
                            |(index, label)| {
                                crate::controls::field(label, colors).child(
                                    crate::controls::text_input(&draft.fields[index], colors)
                                        .aria_label(label),
                                )
                            },
                        ))
                    });
            }
        }
        panel.child(text!("Local Git settings apply to all worktrees of this repository. A managed commit identity can override these values."))
            .child(button("settings-commit-identity","Edit managed identity…",true,colors,cx.listener(|this,_,window,cx|this.open_commit_identity(window,cx))))
            .into_any_element()
    }

    pub(super) fn author_change(&self, cx: &App) -> Option<(desktop_core::LocalAction, String)> {
        let draft = self.dialog.author_draft.as_ref()?.as_ref().ok()?;
        let (author, detail) = if draft.local {
            let [name, email] = draft
                .fields
                .each_ref()
                .map(|input| input.read(cx).value().trim().to_owned());
            let person = desktop_core::IdentityPerson { name, email };
            if !person.is_valid()
                || draft.previous == [Some(person.name.clone()), Some(person.email.clone())]
            {
                return None;
            }
            let detail = format!(
                "Set the local Git author for this repository and its worktrees to {} <{}>?",
                person.name, person.email
            );
            (Some(person), detail)
        } else {
            if draft.previous.iter().all(Option::is_none) {
                return None;
            }
            (
                None,
                format!(
                    "Remove this repository’s local user.name and user.email? Global identity is {} <{}>.",
                    draft.global.0, draft.global.1
                ),
            )
        };
        Some((
            desktop_core::LocalAction::SetLocalAuthor {
                previous: draft.previous.clone(),
                author,
            },
            detail,
        ))
    }
}
