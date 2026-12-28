//! Account selection for Clone and Options must work before a worktree exists.
//! The selected account belongs to the dialog and never reassigns the current repository.
use super::*;

impl Shell {
    pub(in crate::shell) fn load_clone_account(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(service), Some(state)) = (&self.services.github, &mut self.dialog.github) else {
            return;
        };
        let origin = state.account_origin().to_owned();
        let accounts = service.accounts(&origin);
        if let [account] = accounts.as_slice() {
            state.assignments.insert(origin, account.clone());
            self.browse_github_repositories(window, cx);
        }
    }

    pub(in crate::shell) fn account_picker(
        &self,
        cloning: bool,
        colors: Palette,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let mut panel = div().flex().flex_col().gap_2();
        let (Some(service), Some(state)) = (&self.services.github, &self.dialog.github) else {
            return panel
                .child(text!(
                    "GitHub services are unavailable. Check the GitHub transport configuration."
                ))
                .into_any_element();
        };
        let origin = state.account_origin();
        let idle = state.task.is_none();
        if let Some(error) = &state.error {
            panel = panel.child(div().text_color(colors.alert).child(text!(error.clone())));
        }
        if state.sign_in.is_some() {
            return panel
                .child(self.github_account_view(origin, state, colors, cx))
                .into_any_element();
        }
        let mut hosts = service.origins();
        hosts.sort_by_key(|host| host != "https://github.com");
        if hosts.len() > 1 {
            panel = panel.child(div().flex().flex_wrap().gap_1().children(
                hosts.into_iter().enumerate().map(|(row, host)| {
                    button(
                        ("account-host", row),
                        if host == "https://github.com" {
                            "GitHub.com".to_owned()
                        } else {
                            format!("GitHub Enterprise · {host}")
                        },
                        host != origin,
                        colors,
                        cx.listener(move |shell, _, window, cx| {
                            shell.dialog.device_client =
                                Some(cx.new(|cx| InputState::new(window, cx)));
                            let mut next = PullRequests::default();
                            next.account_host = Some(host.clone());
                            shell.dialog.github = Some(next);
                            if cloning {
                                shell.load_clone_account(window, cx);
                            }
                            cx.notify();
                        }),
                    )
                }),
            ));
        } else {
            panel = panel.child(div().type_strong().child(text!("GitHub.com")));
        }
        let accounts = service.accounts(origin);
        if accounts.is_empty() {
            panel = panel.child(text!("Sign in to access your repositories."));
        }
        for (row, account) in accounts.into_iter().enumerate() {
            let label = if cloning {
                if self.github_account(origin) == Some(&account) {
                    format!("Refresh repositories for @{}", account.login)
                } else {
                    format!("Browse as @{}", account.login)
                }
            } else {
                format!("Sign out @{}", account.login)
            };
            panel = panel.child(button(
                ("account-choice", row),
                label,
                idle,
                colors,
                cx.listener(move |shell, _, window, cx| {
                    if cloning {
                        if let Some(state) = &mut shell.dialog.github {
                            state
                                .assignments
                                .insert(account.origin.clone(), account.clone());
                            shell.browse_github_repositories(window, cx);
                        }
                    } else {
                        shell.sign_out_from_options(account.clone(), window, cx);
                    }
                }),
            ));
        }
        if !service.sign_in_available(origin)
            && let Some(field) = &self.dialog.device_client
        {
            panel=panel.child(text!("Enable device flow for your own GitHub app. Enter only the public client ID. Never enter a token or client secret."))
                .child(crate::controls::field("OAuth client ID",colors).child(crate::controls::text_input(field,colors).aria_label("OAuth client ID")));
        }
        panel = panel.child(button(
            "account-add",
            if origin == "https://github.com" {
                "Sign in"
            } else {
                "Sign in to GitHub Enterprise"
            },
            idle,
            colors,
            cx.listener(|shell, _, window, cx| {
                if let Some(state) = &mut shell.dialog.github {
                    state.cloneable.clear();
                    state.browse_repositories = false;
                }
                shell.sign_in_github(window, cx);
            }),
        ));
        if !service.sign_in_available(origin) {
            panel = panel.child(div().text_color(colors.muted).child(text!(format!(
                "Sign in saves the public client ID for {origin} in this profile."
            ))));
        }
        if let Some(field) = &self.dialog.enterprise_server {
            panel=panel.child(crate::controls::field("GitHub Enterprise server",colors).child(crate::controls::text_input(field,colors).aria_label("GitHub Enterprise server")))
                .child(text!("Enter an HTTPS address you trust. Only sign in to a server managed by your organization."))
                .child(button("trust-enterprise","Use this server",idle,colors,cx.listener(|shell,_,window,cx|{
                    let (Some(field),Some(service))=(&shell.dialog.enterprise_server,&shell.services.github) else{return};
                    match service.add_enterprise_server(field.read(cx).value().trim()){
                        Ok(host)=>{
                            let mut next=PullRequests::default();
                            next.account_host=Some(host);
                            shell.dialog.github=Some(next);
                            shell.dialog.enterprise_server=None;
                            shell.dialog.device_client=Some(cx.new(|cx|InputState::new(window,cx)));
                        }
                        Err(error)=>if let Some(state)=&mut shell.dialog.github{state.error=Some(error);}
                    }
                    cx.notify();
                })));
        } else {
            panel = panel.child(crate::controls::link_button(
                "add-enterprise",
                "Sign in to GitHub Enterprise…",
                idle,
                colors,
                cx.listener(|shell, _, window, cx| {
                    let field = cx.new(|cx| InputState::new(window, cx).default_value("https://"));
                    window.focus(&field.focus_handle(cx), cx);
                    shell.dialog.enterprise_server = Some(field);
                    cx.notify();
                }),
            ));
        }
        if !idle {
            panel = panel.child(text!(if state.browse_repositories {
                "Loading repositories…"
            } else {
                "Signing in…"
            }));
        }
        if cloning && state.browse_repositories && idle && state.error.is_none() {
            panel = panel.child(self.github_clone_view(state, colors, cx));
        }
        panel.into_any_element()
    }

    fn sign_out_from_options(
        &mut self,
        account: GitHubAccount,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(service), Some(state)) = (self.services.github.clone(), &mut self.dialog.github)
        else {
            return;
        };
        let cancel = CancelToken::default();
        state.task = Some(cancel.clone());
        state.error = None;
        let target = account.clone();
        let worker = cx.background_spawn(async move { service.sign_out(&target) });
        cx.spawn_in(window, async move |this, cx| {
            let result = worker.await;
            let _ = this.update_in(cx, |shell, _, cx| {
                if result.is_ok() {
                    shell.suppress_check_notifications(&account, None, cx);
                }
                if !cancel.is_cancelled()
                    && let Some(state) = &mut shell.dialog.github
                {
                    state.task = None;
                    state.error = result.err();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
