use super::*;
use crate::controls::{
    Octicon, checkbox, menu_item, menu_separator, octicon, text_area, text_input,
    toolbar_action_button,
};
use desktop_core::{
    AiCli, AiCommand, AiConnection, AssistedProposalSource, CommandTarget, LocalToolInvocation,
    expand_command_template,
};
use std::path::PathBuf;
use std::process::ExitStatus;

pub(super) fn assisted_connection(
    settings: &Preferences,
    services: &ShellServices,
) -> Option<Arc<dyn AssistedProposalSource>> {
    if services.assisted_override {
        return None;
    }
    let settings = &settings.ai_commands;
    let connection = settings.connection(settings.assisted_connection.as_deref()?)?;
    Some(services.connect_ai_cli.as_ref()?(connection))
}

#[derive(Clone, Copy)]
enum EditorPage {
    List,
    Connection(Option<usize>),
    Command(Option<usize>),
}

pub(super) struct AiEditor {
    page: EditorPage,
    name: Entity<InputState>,
    executable: Entity<InputState>,
    prompt: Entity<TextareaState>,
    arguments: Entity<TextareaState>,
    cli: AiCli,
    connection: Option<String>,
    local_command: bool,
    interactive_terminal: bool,
    show_output: bool,
    error: Option<String>,
}

impl AiEditor {
    fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        Self {
            page: EditorPage::List,
            name: cx.new(|cx| InputState::new(window, cx)),
            executable: cx.new(|cx| InputState::new(window, cx)),
            prompt: cx.new(|cx| TextareaState::new(window, cx).rows(5)),
            arguments: cx.new(|cx| TextareaState::new(window, cx).rows(5)),
            cli: AiCli::default(),
            connection: None,
            local_command: false,
            interactive_terminal: false,
            show_output: true,
            error: None,
        }
    }
}

pub(super) enum AiCommandPanel {
    Ready {
        label: String,
        execution: CommandExecution,
        show_output: bool,
    },
    Running,
    Done(Result<CommandResponse, String>),
}

pub(super) enum CommandExecution {
    Ai {
        connection: AiConnection,
        prompt: String,
    },
    Local(LocalToolInvocation),
    Terminal(LocalToolInvocation),
}

pub(super) struct CommandResponse {
    text: SharedString,
    status: Option<ExitStatus>,
}

impl Shell {
    pub(super) fn assisted_source(&self) -> Option<&Arc<dyn AssistedProposalSource>> {
        self.direct_assisted
            .as_ref()
            .or(self.services.assisted.as_ref())
    }

    pub(super) fn commands_toolbar(&self, colors: Palette, cx: &Context<Self>) -> impl IntoElement {
        let expanded = self.overlay == Some(Overlay::AiCommands);
        let left = self.commands_left.clone();
        toolbar_action_button(
            "ai-commands",
            Octicon::TERMINAL,
            "Commands",
            "Actions with repo",
            self.activity().navigable(),
            expanded,
            None,
            colors,
            cx.listener(|this, _, window, cx| this.open(Overlay::AiCommands, window, cx)),
        )
        .aria_description("Actions with repo")
        .aria_expanded(expanded)
        .on_a11y_action(gpui::accesskit::Action::Expand, {
            let shell = cx.weak_entity();
            move |_, window, cx| {
                let _ = shell.update(cx, |this, cx| {
                    if this.activity().navigable() {
                        this.open(Overlay::AiCommands, window, cx);
                    }
                });
            }
        })
        .on_a11y_action(gpui::accesskit::Action::Collapse, {
            let shell = cx.weak_entity();
            move |_, window, cx| {
                let _ = shell.update(cx, |this, cx| {
                    if this.overlay == Some(Overlay::AiCommands) {
                        this.dismiss(window, cx);
                    }
                });
            }
        })
        .w(px(176.))
        .flex_none()
        .child(octicon(
            if expanded {
                Octicon::TRIANGLE_UP
            } else {
                Octicon::TRIANGLE_DOWN
            },
            if expanded {
                colors.toolbar_active_text
            } else {
                colors.toolbar_text
            },
        ))
        .child(
            gpui::canvas(
                move |bounds, _, _| left.set(bounds.left()),
                |_, (), _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_0(),
        )
    }

    pub(super) fn commands_menu(&self, colors: Palette, cx: &Context<Self>) -> gpui::AnyElement {
        div()
            .id("ai-command-menu")
            .flex()
            .flex_col()
            .min_h_0()
            .scroll_y()
            .py_1()
            .children(self.settings.ai_commands.commands.iter().enumerate().map(
                |(index, command)| {
                    menu_item(
                        ("ai-command", index),
                        command.name.clone(),
                        match &command.target {
                            CommandTarget::Ai { .. } => self.services.connect_ai_cli.is_some(),
                            CommandTarget::Local {
                                interactive_terminal: true,
                                ..
                            } => self.services.launch_local_terminal.is_some(),
                            CommandTarget::Local { .. } => self.services.run_local_tool.is_some(),
                        },
                        colors,
                        cx.listener(move |this, _, window, cx| {
                            this.review_ai_command(index, window, cx)
                        }),
                    )
                },
            ))
            .when(!self.settings.ai_commands.commands.is_empty(), |menu| {
                menu.child(menu_separator(colors))
            })
            .child(menu_item(
                "edit-ai-commands",
                "Edit commands",
                true,
                colors,
                cx.listener(|this, _, window, cx| {
                    this.open(Overlay::EditAiCommands, window, cx);
                    this.dialog.ai_editor = Some(AiEditor::new(window, cx));
                }),
            ))
            .into_any_element()
    }

    pub(super) fn commands_editor(&self, colors: Palette, cx: &Context<Self>) -> gpui::AnyElement {
        let Some(editor) = self.dialog.ai_editor.as_ref() else {
            return div().into_any_element();
        };
        let settings = &self.settings.ai_commands;
        let panel =
            div()
                .flex()
                .flex_col()
                .gap_3()
                .when_some(editor.error.clone(), |panel, error| {
                    panel.child(crate::controls::banner(
                        "ai-editor-error",
                        SharedString::from(error),
                        crate::controls::BannerKind::Error,
                        colors,
                    ))
                });
        match editor.page {
            EditorPage::List => panel
                .child(text!("Connections"))
                .when(self.services.assisted_override, |panel| {
                    panel.child(text!("The startup Copilot override is active for Git suggestions."))
                })
                .children(settings.connections.iter().enumerate().map(|(index, connection)| {
                    let active = settings.assisted_connection.as_deref() == Some(&connection.name);
                    let title = format!("{} · {}", connection.name, connection.cli.label());
                    div().flex().gap_2().items_center()
                        .child(button(("edit-ai-connection", index), title, true, colors,
                            cx.listener(move |this, _, window, cx| this.edit_ai_item(EditorPage::Connection(Some(index)), window, cx))))
                        .child(button(("use-ai-connection", index),
                            if active { "Used for Git suggestions" } else { "Use for Git suggestions" },
                            !active, colors,
                            cx.listener(move |this, _, window, cx| {
                                let settings = &mut this.settings.ai_commands;
                                settings.assisted_connection = Some(settings.connections[index].name.clone());
                                this.save_ai_preferences(window, cx);
                            })))
                }))
                .child(div().flex().gap_2()
                    .child(button("add-ai-connection", "Add connection", true, colors,
                        cx.listener(|this, _, window, cx| this.edit_ai_item(EditorPage::Connection(None), window, cx))))
                    .when(settings.assisted_connection.is_some(), |row| row.child(button(
                        "use-default-ai-connection", "Use default Git provider", true, colors,
                        cx.listener(|this, _, window, cx| {
                            this.settings.ai_commands.assisted_connection = None;
                            this.save_ai_preferences(window, cx);
                        }),
                    ))))
                .child(text!("Commands"))
                .children(settings.commands.iter().enumerate().map(|(index, command)| {
                    let target = match &command.target {
                        CommandTarget::Ai { connection, .. } => connection.clone(),
                        CommandTarget::Local { program, .. } => program.display().to_string(),
                    };
                    button(("edit-ai-command", index), format!("{} · {target}", command.name), true, colors,
                        cx.listener(move |this, _, window, cx| this.edit_ai_item(EditorPage::Command(Some(index)), window, cx)))
                }))
                .child(button("add-ai-command", "Add command", true, colors,
                    cx.listener(|this, _, window, cx| this.edit_ai_item(EditorPage::Command(None), window, cx))))
                .into_any_element(),
            EditorPage::Connection(index) => panel
                .child(text!("Connection name"))
                .child(text_input(&editor.name, colors).aria_label("Connection name"))
                .child(div().flex().flex_wrap().gap_2().children([AiCli::Codex, AiCli::Claude, AiCli::Custom].map(|cli| {
                    button(cli.label(), cli.label(), true, colors, cx.listener(move |this, _, _, cx| {
                        if let Some(editor) = this.dialog.ai_editor.as_mut() {
                            editor.cli = cli;
                            cx.notify();
                        }
                    })).when(editor.cli == cli, |item| item.bg(colors.surface_alt).aria_description("Selected"))
                })))
                .child(Self::program_field(
                    "choose-ai-runtime",
                    "Absolute executable path",
                    "Absolute executable path",
                    "Choose a connection executable",
                    &editor.executable,
                    Self::editing_command_executable,
                    colors,
                    cx,
                ))
                .child(div().text_color(colors.muted).child(text!(if editor.cli == AiCli::Custom {
                    "The executable reads the prompt on stdin and returns its response on stdout."
                } else {
                    "Sign in once in the installed CLI. Desktop Native uses that saved login."
                })))
                .child(self.ai_editor_buttons(index.is_some(), colors, cx))
                .into_any_element(),
            EditorPage::Command(index) => panel
                .child(text!("Command name"))
                .child(text_input(&editor.name, colors).aria_label("Command name"))
                .child(div().flex().gap_2().children([
                    ("ai-command-kind-prompt", "AI prompt", false),
                    ("ai-command-kind-local", "Local executable", true),
                ].map(|(id, label, local)| {
                    button(id, label, local || !settings.connections.is_empty(), colors,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = this.dialog.ai_editor.as_mut() {
                                editor.local_command = local;
                                editor.error = None;
                                cx.notify();
                            }
                        }))
                        .when(editor.local_command == local, |item| item.bg(colors.surface_alt).aria_description("Selected"))
                })))
                .when(editor.local_command, |panel| panel
                    .child(Self::program_field(
                        "choose-local-command-program",
                        "Executable path or name on PATH",
                        "Program to run",
                        "Choose a local executable",
                        &editor.executable,
                        Self::editing_command_executable,
                        colors,
                        cx,
                    ))
                    .child(text!("Arguments"))
                    .child(text_area(&editor.arguments, colors).aria_label("Command arguments"))
                    .child(div().text_color(colors.muted).child(text!("Enter one argument per line. Spaces and quotes are passed as entered. The current worktree is the working directory when a repository is open."))))
                .when(!editor.local_command, |panel| panel
                .child(text!("Connection"))
                .child(div().flex().flex_wrap().gap_2().children(settings.connections.iter().enumerate().map(|(index, connection)| {
                    button(("choose-ai-connection", index), connection.name.clone(), true, colors,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = this.dialog.ai_editor.as_mut() {
                                editor.connection = Some(this.settings.ai_commands.connections[index].name.clone());
                                cx.notify();
                            }
                        })).when(editor.connection.as_ref() == Some(&connection.name), |item| {
                            item.bg(colors.surface_alt).aria_description("Selected")
                        })
                })))
                .child(text!("Prompt"))
                .child(text_area(&editor.prompt, colors).aria_label("Command prompt")))
                .child(div().text_color(colors.muted).child(text!("{{repo_path}} inserts the current worktree path. {{selected_path}} inserts one selected file’s repository-relative path.")))
                .when(editor.local_command, |panel| panel
                    .child(div().flex().items_center().gap_2()
                        .child(checkbox("interactive-command-terminal", "Run in interactive terminal",
                            if editor.interactive_terminal { Toggled::True } else { Toggled::False },
                            self.services.launch_local_terminal.is_some(), colors,
                            cx.listener(|this, _, _, cx| {
                                if let Some(editor) = this.dialog.ai_editor.as_mut() {
                                    editor.interactive_terminal = !editor.interactive_terminal;
                                    cx.notify();
                                }
                            })))
                        .child(gpui::Text::new_inaccessible("Run in interactive terminal".into()))))
                .when(!editor.local_command || !editor.interactive_terminal, |panel| panel
                .child(div().flex().items_center().gap_2()
                    .child(checkbox("show-command-output", "Show output",
                        if editor.show_output { Toggled::True } else { Toggled::False }, true, colors,
                        cx.listener(|this, _, _, cx| {
                            if let Some(editor) = this.dialog.ai_editor.as_mut() {
                                editor.show_output = !editor.show_output;
                                cx.notify();
                            }
                        })))
                    .child(gpui::Text::new_inaccessible("Show output".into()))))
                .child(self.ai_editor_buttons(index.is_some(), colors, cx))
                .into_any_element(),
        }
    }

    fn editing_command_executable(&self, field: &Entity<InputState>) -> bool {
        self.overlay == Some(Overlay::EditAiCommands)
            && self.dialog.ai_editor.as_ref().is_some_and(|editor| {
                &editor.executable == field
                    && (matches!(editor.page, EditorPage::Connection(_))
                        || (matches!(editor.page, EditorPage::Command(_)) && editor.local_command))
            })
    }

    fn ai_editor_buttons(
        &self,
        remove: bool,
        colors: Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .gap_2()
            .child(button(
                "save-ai-item",
                "Save",
                true,
                colors,
                cx.listener(|this, _, window, cx| {
                    this.save_ai_item(false, window, cx);
                }),
            ))
            .when(remove, |row| {
                row.child(button(
                    "remove-ai-item",
                    "Remove",
                    true,
                    colors,
                    cx.listener(|this, _, window, cx| this.save_ai_item(true, window, cx)),
                ))
            })
            .child(button(
                "cancel-ai-edit",
                "Back",
                true,
                colors,
                cx.listener(|this, _, window, cx| {
                    this.edit_ai_item(EditorPage::List, window, cx);
                }),
            ))
    }

    fn edit_ai_item(&mut self, page: EditorPage, window: &mut Window, cx: &mut Context<Self>) {
        let mut editor = AiEditor::new(window, cx);
        let settings = &self.settings.ai_commands;
        match page {
            EditorPage::Connection(Some(index)) => {
                let connection = &settings.connections[index];
                editor.cli = connection.cli;
                editor.name.update(cx, |field, cx| {
                    field.set_value(connection.name.clone(), window, cx)
                });
                editor.executable.update(cx, |field, cx| {
                    field.set_value(
                        connection.executable.to_string_lossy().into_owned(),
                        window,
                        cx,
                    )
                });
            }
            EditorPage::Command(Some(index)) => {
                let command = &settings.commands[index];
                editor.show_output = command.show_output;
                editor.connection = settings.connections.first().map(|entry| entry.name.clone());
                editor.name.update(cx, |field, cx| {
                    field.set_value(command.name.clone(), window, cx)
                });
                match &command.target {
                    CommandTarget::Ai { connection, prompt } => {
                        editor.connection = Some(connection.clone());
                        editor
                            .prompt
                            .update(cx, |field, cx| field.set_value(prompt.clone(), window, cx));
                    }
                    CommandTarget::Local {
                        program,
                        arguments,
                        interactive_terminal,
                    } => {
                        editor.local_command = true;
                        editor.interactive_terminal = *interactive_terminal;
                        editor.executable.update(cx, |field, cx| {
                            field.set_value(program.to_string_lossy().into_owned(), window, cx)
                        });
                        editor.arguments.update(cx, |field, cx| {
                            let text = arguments
                                .iter()
                                .map(|value| format!("{value}\n"))
                                .collect::<String>();
                            field.set_value(text, window, cx);
                        });
                    }
                }
            }
            EditorPage::Command(None) => {
                editor.local_command = settings.connections.is_empty();
                editor.connection = settings
                    .connections
                    .first()
                    .map(|connection| connection.name.clone())
            }
            _ => {}
        }
        editor.page = page;
        if !matches!(editor.page, EditorPage::List) {
            editor.name.update(cx, |field, cx| field.focus(window, cx));
        } else {
            window.focus(&self.overlay_focus, cx);
        }
        self.dialog.ai_editor = Some(editor);
        cx.notify();
    }

    fn save_ai_item(&mut self, remove: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.dialog.ai_editor.as_mut() else {
            return;
        };
        if let Err(error) = update_ai_settings(&mut self.settings.ai_commands, editor, remove, cx) {
            editor.error = Some(error.into());
            cx.notify();
            return;
        }
        self.save_ai_preferences(window, cx);
        self.edit_ai_item(EditorPage::List, window, cx);
    }

    fn save_ai_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.direct_assisted = assisted_connection(&self.settings, &self.services);
        self.queue_save(window, cx);
        cx.notify();
    }

    fn review_ai_command(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.activity().interactive() || self.overlay != Some(Overlay::AiCommands) {
            return;
        }
        let settings = &self.settings.ai_commands;
        let Some(command) = settings.commands.get(index) else {
            return;
        };
        let repository = self
            .inspection()
            .map(|inspection| inspection.worktree.root.as_path());
        let selected = command
            .target
            .uses_selected_path()
            .then(|| self.ai_selected_path(cx))
            .flatten();
        let expand = |text: &str| expand_command_template(text, repository, selected.as_deref());
        let execution = match &command.target {
            CommandTarget::Ai { connection, prompt } => settings
                .connection(connection)
                .ok_or("The command's connection is unavailable.")
                .and_then(|connection| {
                    expand(prompt).map(|prompt| CommandExecution::Ai {
                        connection: connection.clone(),
                        prompt,
                    })
                }),
            CommandTarget::Local {
                program,
                arguments,
                interactive_terminal,
            } => arguments
                .iter()
                .map(|argument| expand(argument))
                .collect::<Result<Vec<_>, _>>()
                .map(|arguments| {
                    let invocation = LocalToolInvocation {
                        program: program.clone(),
                        arguments,
                        directory: repository.map(std::path::Path::to_owned),
                    };
                    if *interactive_terminal {
                        CommandExecution::Terminal(invocation)
                    } else {
                        CommandExecution::Local(invocation)
                    }
                }),
        };
        let panel = match execution {
            Ok(execution) => AiCommandPanel::Ready {
                label: command.name.clone(),
                execution,
                show_output: command.show_output,
            },
            Err(error) => AiCommandPanel::Done(Err(error.into())),
        };
        self.open(Overlay::AiCommandResult, window, cx);
        self.dialog.ai_command = Some(panel);
        cx.notify();
    }

    fn ai_selected_path(&self, cx: &App) -> Option<String> {
        self.inspection()?;
        if self.tab == Tab::Changes {
            let changes = self.selected_visible_changes(cx);
            return match changes.as_slice() {
                [change] => Some(change.path.to_string()),
                _ => None,
            };
        }
        self.diff
            .read(cx)
            .state
            .query
            .as_ref()
            .filter(|query| query.change().is_none())
            .map(|query| query.path().to_string())
    }

    pub(super) fn ai_command_result(
        &self,
        colors: Palette,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let panel = div().flex().flex_col().gap_2();
        match self.dialog.ai_command.as_ref() {
            Some(AiCommandPanel::Ready {
                label,
                execution: CommandExecution::Ai { connection, prompt },
                ..
            }) => panel
                .child(text!(format!("Send \"{label}\" to {}?", connection.name)))
                .child(div().whitespace_normal().child(gpui::Text::new(
                    "ai-command-prompt".into(),
                    prompt.clone().into(),
                ))),
            Some(AiCommandPanel::Ready {
                label,
                execution:
                    CommandExecution::Local(invocation) | CommandExecution::Terminal(invocation),
                ..
            }) => {
                let arguments = invocation
                    .arguments
                    .iter()
                    .map(|argument| format!("{argument:?}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                panel
                    .child(text!(format!("Run \"{label}\"?")))
                    .child(text!("Executable"))
                    .child(text!(invocation.program.display().to_string()))
                    .when(!arguments.is_empty(), |panel| {
                        panel
                            .child(text!("Arguments"))
                            .child(div().whitespace_normal().child(text!(arguments)))
                    })
                    .child(text!("Working directory"))
                    .child(text!(invocation.directory.as_ref().map_or_else(
                        || "Desktop Native’s working directory".into(),
                        |path| path.display().to_string(),
                    )))
            }
            Some(AiCommandPanel::Running) => panel.child(status(
                "ai-command-running",
                "Running command…",
                false,
                colors,
            )),
            Some(AiCommandPanel::Done(Ok(result))) => panel
                .when_some(result.status, |panel, status| {
                    panel.child(text!(format!("Process finished with {status}.")))
                })
                .when(result.text.is_empty(), |panel| {
                    panel.child(text!("No output."))
                })
                .when(!result.text.is_empty(), |panel| {
                    panel
                        .child(div().whitespace_normal().child(gpui::Text::new(
                            "ai-command-response".into(),
                            result.text.clone(),
                        )))
                        .child(button(
                            "copy-ai-command-result",
                            if result.status.is_some() {
                                "Copy output"
                            } else {
                                "Copy response"
                            },
                            true,
                            colors,
                            cx.listener(|this, _, _, cx| {
                                if let Some(AiCommandPanel::Done(Ok(result))) =
                                    this.dialog.ai_command.as_ref()
                                {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        result.text.to_string(),
                                    ));
                                }
                            }),
                        ))
                }),
            Some(AiCommandPanel::Done(Err(error))) => panel.child(crate::controls::banner(
                "ai-command-error",
                SharedString::from(error.clone()),
                crate::controls::BannerKind::Error,
                colors,
            )),
            None => panel,
        }
        .into_any_element()
    }

    pub(super) fn ai_command_ready(&self) -> bool {
        self.activity().idle()
            && match &self.dialog.ai_command {
                Some(AiCommandPanel::Ready {
                    execution: CommandExecution::Ai { .. },
                    ..
                }) => self.services.connect_ai_cli.is_some(),
                Some(AiCommandPanel::Ready {
                    execution: CommandExecution::Local(_),
                    ..
                }) => self.services.run_local_tool.is_some(),
                Some(AiCommandPanel::Ready {
                    execution: CommandExecution::Terminal(_),
                    ..
                }) => self.services.launch_local_terminal.is_some(),
                _ => false,
            }
    }

    pub(super) fn run_ai_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ai_command_ready() {
            return;
        }
        let Some(AiCommandPanel::Ready {
            execution,
            show_output,
            ..
        }) = self.dialog.ai_command.take()
        else {
            return;
        };
        if let CommandExecution::Terminal(invocation) = execution {
            self.open_command_terminal(invocation, window, cx);
            return;
        }
        let cancel = CancelToken::default();
        if show_output {
            self.dialog.assisted_cancel = Some(cancel.clone());
            self.dialog.ai_command = Some(AiCommandPanel::Running);
        } else {
            self.dismiss(window, cx);
            self.hidden_command_cancel = Some(cancel.clone());
            self.notice = Some("Running command…".into());
        }
        let refresh_repository = matches!(&execution, CommandExecution::Local(_));
        let connect_ai_cli = self.services.connect_ai_cli.clone();
        let run_local_tool = self.services.run_local_tool.clone();
        let worker = cx.background_spawn(async move {
            match execution {
                CommandExecution::Ai { connection, prompt } => {
                    connect_ai_cli.expect("checked connection")(&connection)
                        .run_command(&prompt, &cancel)
                        .map(|text| CommandResponse {
                            text: text.into(),
                            status: None,
                        })
                }
                CommandExecution::Local(invocation) => run_local_tool
                    .expect("checked local tool runner")(
                    invocation, show_output, &cancel
                )
                .map(|output| CommandResponse {
                    text: output.text.into(),
                    status: Some(output.status),
                }),
                CommandExecution::Terminal(_) => unreachable!("terminal launch handled above"),
            }
        });
        self.local_task = Some(cx.spawn_in(window, async move |weak, cx| {
            let result = worker.await;
            let _ = weak.update_in(cx, |shell, window, cx| {
                shell.local_task.take();
                if show_output && shell.overlay == Some(Overlay::AiCommandResult) {
                    shell.dialog.assisted_cancel.take();
                    shell.dialog.ai_command = Some(AiCommandPanel::Done(result));
                } else if !show_output {
                    shell.hidden_command_cancel.take();
                    let notice = match result {
                        Ok(result) => match result.status {
                            Some(status) if !status.success() => {
                                format!("Command ended with {status}.")
                            }
                            _ => "Command completed.".into(),
                        },
                        Err(error) => error,
                    };
                    shell.notice = Some(notice.into());
                }
                let pending = std::mem::take(&mut shell.refresh_pending);
                if refresh_repository || pending {
                    shell.refresh(window, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_command_terminal(
        &mut self,
        invocation: LocalToolInvocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(launch) = self.services.launch_local_terminal.clone() else {
            return;
        };
        self.dismiss(window, cx);
        let worker = cx.background_spawn(async move { launch(invocation) });
        self.local_task = Some(cx.spawn_in(window, async move |weak, cx| {
            let result = worker.await;
            let _ = weak.update_in(cx, |shell, window, cx| {
                shell.local_task.take();
                shell.notice = Some(
                    result
                        .err()
                        .unwrap_or_else(|| "Interactive terminal opened.".into())
                        .into(),
                );
                if std::mem::take(&mut shell.refresh_pending) {
                    shell.refresh(window, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

fn update_ai_settings(
    settings: &mut desktop_core::AiCommands,
    editor: &AiEditor,
    remove: bool,
    cx: &App,
) -> Result<(), &'static str> {
    let name = editor.name.read(cx).value().trim().to_owned();
    if !remove && (name.is_empty() || name.len() > 80) {
        return Err("Enter a name of up to 80 bytes.");
    }
    match (editor.page, remove) {
        (EditorPage::Connection(Some(index)), true) => {
            let name = &settings.connections[index].name;
            if settings
                .commands
                .iter()
                .any(|command| matches!(&command.target, CommandTarget::Ai { connection, .. } if connection == name))
            {
                return Err("Move or remove the commands using this connection first.");
            }
            if settings.assisted_connection.as_ref() == Some(name) {
                settings.assisted_connection = None;
            }
            settings.connections.remove(index);
        }
        (EditorPage::Connection(index), false) => {
            if settings
                .connections
                .iter()
                .enumerate()
                .any(|(i, item)| Some(i) != index && item.name.eq_ignore_ascii_case(&name))
            {
                return Err("A connection already uses this name.");
            }
            let executable = PathBuf::from(editor.executable.read(cx).value().trim());
            if !executable.is_absolute()
                || (cfg!(windows)
                    && !executable
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
            {
                return Err("Enter an absolute path to the executable (.exe on Windows).");
            }
            let connection = AiConnection {
                name,
                cli: editor.cli,
                executable,
            };
            if let Some(index) = index {
                let old = std::mem::replace(&mut settings.connections[index], connection);
                let name = &settings.connections[index].name;
                for command in &mut settings.commands {
                    if let CommandTarget::Ai { connection, .. } = &mut command.target
                        && *connection == old.name
                    {
                        connection.clone_from(name);
                    }
                }
                if settings.assisted_connection.as_ref() == Some(&old.name) {
                    settings.assisted_connection = Some(name.clone());
                }
            } else {
                settings.connections.push(connection);
            }
        }
        (EditorPage::Command(Some(index)), true) => {
            settings.commands.remove(index);
        }
        (EditorPage::Command(index), false) => {
            if settings
                .commands
                .iter()
                .enumerate()
                .any(|(i, item)| Some(i) != index && item.name.eq_ignore_ascii_case(&name))
            {
                return Err("A command already uses this name.");
            }
            let target = if editor.local_command {
                let program = PathBuf::from(editor.executable.read(cx).value().trim());
                if !program.is_absolute() && program.file_name() != Some(program.as_os_str()) {
                    return Err("Enter an absolute path or an executable name on PATH.");
                }
                let arguments = editor.arguments.read(cx).value();
                CommandTarget::Local {
                    program,
                    arguments: arguments.lines().map(str::to_owned).collect(),
                    interactive_terminal: editor.interactive_terminal,
                }
            } else {
                let prompt = editor.prompt.read(cx).value().trim().to_owned();
                if prompt.is_empty() || prompt.len() > 16 * 1024 {
                    return Err("Enter a prompt of up to 16 KiB.");
                }
                let connection = editor
                    .connection
                    .as_deref()
                    .and_then(|name| settings.connection(name))
                    .ok_or("Choose a connection.")?
                    .name
                    .clone();
                CommandTarget::Ai { connection, prompt }
            };
            let command = AiCommand {
                name,
                target,
                show_output: editor.show_output,
            };
            if let Some(index) = index {
                settings.commands[index] = command;
            } else {
                settings.commands.push(command);
            }
        }
        _ => {}
    }
    Ok(())
}
