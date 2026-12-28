//! Import only absolute tool directories from an explicitly selected shell.
//! Never start in a repository, cache credentials or override Git's own helpers.
use super::{CommandSpec, Git};
use desktop_core::{CancelToken, HookSettings, HookShell};
use std::{
    ffi::OsString,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
struct State {
    settings: HookSettings,
    cached: Option<OsString>,
}
#[derive(Default)]
pub struct HookPath(Mutex<State>);

impl HookPath {
    pub fn configure(&self, settings: HookSettings) {
        if let Ok(mut state) = self.0.lock()
            && settings != state.settings
        {
            state.settings = settings;
            state.cached = None;
        }
    }
}

impl Git {
    pub fn with_hook_path(mut self, config: Arc<HookPath>) -> Self {
        self.hook_path = config;
        self
    }

    pub(super) fn apply_hook_path(
        &self,
        spec: &mut CommandSpec,
        cancel: &CancelToken,
    ) -> Result<(), String> {
        let (settings, cached) = {
            let state = self
                .hook_path
                .0
                .lock()
                .map_err(|_| "Hook preferences unavailable.")?;
            if !state.settings.enabled {
                return Ok(());
            }
            (state.settings, state.cached.clone())
        };
        let path = if let Some(cached) = cached {
            cached
        } else {
            let path = self.read_hook_path(settings.shell, cancel)?;
            if settings.cache
                && let Ok(mut state) = self.hook_path.0.lock()
                && state.settings == settings
            {
                state.cached = Some(path.clone());
            }
            path
        };
        spec.environment
            .retain(|(key, _)| !key.eq_ignore_ascii_case("PATH"));
        spec.environment.push(("PATH".into(), path));
        Ok(())
    }

    fn read_hook_path(&self, shell: HookShell, cancel: &CancelToken) -> Result<OsString, String> {
        let system = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .map(|root| root.join("System32"));
        let program = match shell {
            HookShell::GitBash => self
                .executable
                .parent()
                .filter(|dir| {
                    matches!(
                        dir.file_name().and_then(|s| s.to_str()),
                        Some("bin" | "cmd")
                    )
                })
                .and_then(|dir| dir.parent())
                .and_then(|dir| match dir.file_name()?.to_str()? {
                    "mingw64" | "mingw32" | "usr" => dir.parent(),
                    _ => Some(dir),
                })
                .filter(|dir| dir.parent().is_some())
                .map(|dir| dir.join("bin/bash.exe")),
            HookShell::CommandPrompt => system.map(|dir| dir.join("cmd.exe")),
            HookShell::PowerShell => {
                system.map(|dir| dir.join("WindowsPowerShell/v1.0/powershell.exe"))
            }
            HookShell::PowerShellCore => std::env::var_os("ProgramFiles")
                .map(|dir| PathBuf::from(dir).join("PowerShell/7/pwsh.exe")),
        }
        .filter(|path| path.is_absolute() && path.is_file())
        .ok_or("Selected hook shell unavailable. Check Options > Git > Hooks.")?;
        let arguments = match shell {
            HookShell::GitBash => vec![
                "--login",
                "-c",
                r#"printf '\nDESKTOP_PATH=%s\n' "$(cygpath -wp "$PATH")""#,
            ],
            HookShell::CommandPrompt => vec!["/q", "/c", "set PATH"],
            _ => vec![
                "-NoLogo",
                "-NonInteractive",
                "-Command",
                "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Write-Output ('DESKTOP_PATH=' + $env:Path)",
            ],
        };
        let request = CommandSpec {
            directory: program
                .parent()
                .ok_or("Invalid shell location.")?
                .to_owned(),
            program,
            arguments: arguments.into_iter().map(Into::into).collect(),
            stdin: None,
            environment: Vec::new(),
            strip_environment_prefix: "GIT_",
            timeout: Duration::from_secs(10),
            output_limit: 256 * 1024,
            diagnostic_limit: 4096,
            nul_output: false,
        };
        let error = "Could not load the tool search path. Check Options > Git > Hooks.";
        let output = self.process.run(&request, cancel).map_err(|_| error)?;
        if !output.status.success() {
            return Err(error.into());
        }
        let stdout = std::str::from_utf8(&output.stdout).map_err(|_| error)?;
        let raw = stdout
            .lines()
            .rev()
            .find_map(|line| {
                let (key, value) = line.split_once('=')?;
                key.eq_ignore_ascii_case(if shell == HookShell::CommandPrompt {
                    "PATH"
                } else {
                    "DESKTOP_PATH"
                })
                .then_some(value)
            })
            .filter(|path| !path.is_empty())
            .ok_or(error)?;
        std::env::join_paths(
            self.search_path
                .iter()
                .cloned()
                .chain(std::env::split_paths(raw).filter(|path| path.is_absolute())),
        )
        .map_err(|_| error.into())
    }
}
