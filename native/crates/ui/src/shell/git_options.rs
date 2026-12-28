//! Git options are drafts until Save. Re-read the global settings before changing them.
use super::*;

pub(super) struct GitOptions {
    fields: [Entity<InputState>; 3],
    original: Option<[String; 3]>,
    tab: usize,
    editing: bool,
    accounts: Vec<desktop_core::GitHubAccount>,
    error: Option<String>,
    _read: Task<()>,
}

impl Shell {
    pub(super) fn load_git_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let service = self.services.repositories.service.clone();
        let registration = self.active.and_then(|id| self.registration(id)).cloned();
        let github = self.services.github.clone();
        let worker = cx.background_spawn(async move {
            let token = CancelToken::default();
            let (name, email) = service.global_identity(&token)?;
            let branch = service.initial_branch(&token)?;
            let mut accounts = Vec::new();
            if let (Some(registration), Some(github)) = (registration, github) {
                for origin in github.origins() {
                    if let Ok(Some(account)) = service.github_assignment(&registration, &origin)
                        && github
                            .accounts(&origin)
                            .iter()
                            .any(|known| known.same_identity(&account))
                    {
                        accounts.push(account);
                    }
                }
            }
            Ok::<_, desktop_core::ServiceError>(([name, email, branch], accounts))
        });
        let read = cx.spawn_in(window, async move |weak, cx| {
            let result = worker.await;
            let _ = weak.update_in(cx, |shell, window, cx| {
                let Some(options) = &mut shell.dialog.git_options else {
                    return;
                };
                match result {
                    Ok((values, accounts)) => {
                        options.accounts = accounts;
                        for (field, value) in options.fields.iter().zip(&values) {
                            field
                                .update(cx, |field, cx| field.set_value(value.clone(), window, cx));
                        }
                        options.original = Some(values);
                    }
                    Err(error) => options.error = Some(error.message),
                }
                cx.notify();
            });
        });
        self.dialog.git_options = Some(GitOptions {
            fields: std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx))),
            original: None,
            tab: 0,
            editing: false,
            accounts: Vec::new(),
            error: None,
            _read: read,
        });
    }

    pub(super) fn git_author_tab(&self) -> bool {
        self.dialog
            .git_options
            .as_ref()
            .is_some_and(|options| options.tab == 0)
    }

    pub(super) fn git_preferences(&self, colors: Palette, cx: &Context<Self>) -> gpui::AnyElement {
        let Some(options) = &self.dialog.git_options else {
            return div().into_any_element();
        };
        let mut body = div().flex().flex_col().gap_3().child(
            div()
                .id("git-options")
                .role(Role::TabList)
                .aria_label("Git options")
                .flex()
                .children(
                    ["Author", "Default branch", "Hooks"]
                        .into_iter()
                        .enumerate()
                        .map(|(tab, title)| {
                            let active = options.tab == tab;
                            button(
                                ("git-options-tab", tab),
                                title,
                                true,
                                colors,
                                cx.listener(move |shell, _, _, cx| {
                                    if let Some(options) = &mut shell.dialog.git_options {
                                        options.tab = tab;
                                    }
                                    cx.notify();
                                }),
                            )
                            .role(Role::Tab)
                            .aria_selected(active)
                            .flex_1()
                            .when(active, |item| {
                                item.border_b_2().border_color(colors.tab_active)
                            })
                        }),
                ),
        );
        if let Some(error) = &options.error {
            body = body.child(div().text_color(colors.alert).child(text!(error.clone())));
        }
        let field = |index: usize, label: &'static str| {
            crate::controls::field(label, colors).child(
                crate::controls::text_input(&options.fields[index], colors).aria_label(label),
            )
        };
        match options.tab {
            2=>body.child(self.hook_options(colors,cx)),
            _ if options.original.is_none()=>body.when(options.error.is_none(),|body|body.child(text!("Reading global Git configuration…"))),
            1=>body.child(field(2,"Default branch name for new repositories"))
                .child(text!("This changes init.defaultBranch in your global Git configuration. Existing branches are unaffected.")),
            _=>body.child(div().type_strong().child(text!("Commit name and email")))
                .child(text!("Use Git configuration"))
                .child(text!("These values apply to all repositories unless overridden. Saving updates your global Git configuration."))
                .child(div().flex().items_center().gap_2().child(div().flex_1().child(text!(format!("{}  {}",options.fields[0].read(cx).value(), options.fields[1].read(cx).value()))))
                    .child(button("edit-global-author",if options.editing {"Done"} else {"Edit"},true,colors,cx.listener(|shell,_,_,cx|{
                        if let Some(options)=&mut shell.dialog.git_options {options.editing = !options.editing;}
                        cx.notify();
                    }))))
                .when(options.editing,|body|body.child(field(0,"Name")).child(field(1,"Email")))
                .children(options.accounts.iter().enumerate().map(|(index,account)|{
                    let target=account.clone();
                    button(("account-author",index),format!("Review commit identity for @{} on {}",account.login,account.origin),true,colors,cx.listener(move |this,_,window,cx|{
                        this.review_assigned_commit_identity(target.clone(),false,window,cx);
                    }))
                }))
                .child(button("pref-git-identity","Edit commit identity…",self.active.is_some(),colors,cx.listener(|shell,_,window,cx|shell.open_commit_identity(window,cx))))
                .child(div().text_color(colors.muted).child(text!("Opening worktree identity cancels unsaved Options changes."))),
        }.into_any_element()
    }

    fn hook_options(&self, colors: Palette, cx: &Context<Self>) -> gpui::Div {
        use desktop_core::HookShell::*;
        let hooks = self.settings.hooks;
        let toggle = |id: &'static str, label: &'static str, checked: bool, cache: bool| {
            let flip = move |this: &mut Shell,
                             _: &gpui::ClickEvent,
                             _: &mut Window,
                             cx: &mut Context<Shell>| {
                if cache {
                    this.settings.hooks.cache = !checked;
                } else {
                    this.settings.hooks.enabled = !checked;
                }
                cx.notify();
            };
            div()
                .flex()
                .gap_2()
                .items_center()
                .child(crate::controls::checkbox(
                    id,
                    label,
                    if checked {
                        Toggled::True
                    } else {
                        Toggled::False
                    },
                    true,
                    colors,
                    cx.listener(flip),
                ))
                .child(
                    div()
                        .id(ElementId::Name(format!("label-{id}").into()))
                        .cursor_pointer()
                        .on_click(cx.listener(flip))
                        .child(gpui::Text::new_inaccessible(label.into())),
                )
        };
        div().flex().flex_col().gap_3().child(toggle("hook-env","Load shell environment for Git hooks",hooks.enabled,false))
            .child(text!("Run the selected shell’s startup profile and use its tool search path for local Git operations. Only PATH is imported."))
            .when(hooks.enabled,|panel|panel.child(div().type_strong().child(text!("Shell")))
                .children([(GitBash,"Git Bash"),(PowerShell,"Windows PowerShell"),(PowerShellCore,"PowerShell 7"),(CommandPrompt,"Command Prompt")].into_iter().enumerate().map(|(index,(shell,label))|{
                    crate::controls::radio(("hook-shell",index),label,hooks.shell==shell,true,colors,cx.listener(move |this,_,_,cx|{
                        this.settings.hooks.shell=shell;
                        cx.notify();
                    }))
                })).child(toggle("hook-cache","Cache the shell environment for this session",hooks.cache,true)))
    }

    pub(super) fn save_git_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.local_task.is_some() {
            return;
        }
        let changes = self.dialog.git_options.as_ref().and_then(|options| {
            let original = options.original.clone()?;
            let current = options
                .fields
                .each_ref()
                .map(|f| f.read(cx).value().trim().to_owned());
            (current != original).then_some((original, current))
        });
        let Some((old, new)) = changes else {
            self.saved_preferences = None;
            self.queue_save(window, cx);
            self.dismiss(window, cx);
            return;
        };
        if old[2] != new[2] && !super::reference_dialog::valid_name(&new[2]) {
            self.notice = Some("Enter a valid default branch name.".into());
            cx.notify();
            return;
        }
        if old[..2] != new[..2]
            && !(desktop_core::IdentityPerson {
                name: new[0].clone(),
                email: new[1].clone(),
            })
            .is_valid()
        {
            self.notice = Some("Enter a valid Git name and email address.".into());
            cx.notify();
            return;
        }
        let service = self.services.repositories.service.clone();
        let worker = cx.background_spawn(async move {
            let token = CancelToken::default();
            let (name, email) = service.global_identity(&token).map_err(|e| e.message)?;
            let branch = service.initial_branch(&token).map_err(|e| e.message)?;
            if [name, email, branch] != old {
                return Err("Git configuration changed. Reopen Options before saving.".to_owned());
            }
            if old[..2] != new[..2] {
                service
                    .set_global_identity(&new[0], &new[1], &token)
                    .map_err(|e| e.message)?;
            }
            if old[2] != new[2] {
                service
                    .set_initial_branch(&new[2], &token)
                    .map_err(|e| e.message)?;
            }
            Ok(())
        });
        self.local_task = Some(cx.spawn_in(window, async move |weak, cx| {
            let result = worker.await;
            let _ = weak.update_in(cx, |shell, window, cx| {
                shell.local_task.take();
                shell.commit_author_stale = true;
                if let Err(error) = result {
                    shell.notice = Some(error.into());
                } else if shell.overlay == Some(Overlay::Preferences) {
                    shell.saved_preferences = None;
                    shell.queue_save(window, cx);
                    shell.dismiss(window, cx);
                }
                shell.resume_refresh(window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }
}
