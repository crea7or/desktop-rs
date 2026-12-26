use crate::copilot::{ModelRequest, conflict_request, message_request, plan_request};
use desktop_core::{
    AiCli, AiConnection, AssistedProposalInput, AssistedProposalSource, CancelToken, CommandSpec,
    ConflictPrompt, ProcessError, ProcessExecutor,
};
use serde_json::Value;
use std::{ffi::OsString, fs, io::Read as _, path::Path, time::Duration};

const OUTPUT_LIMIT: usize = 256 * 1024;

pub(crate) struct AiCliSource(pub AiConnection);

impl AssistedProposalSource for AiCliSource {
    fn label(&self) -> &str {
        &self.0.name
    }

    fn sends_content(&self) -> bool {
        true
    }

    fn propose(
        &self,
        input: &AssistedProposalInput,
        cancel: &CancelToken,
    ) -> Result<Vec<u8>, String> {
        self.generate(plan_request(input)?, cancel)
    }

    fn suggest_message(
        &self,
        input: &AssistedProposalInput,
        cancel: &CancelToken,
    ) -> Result<Vec<u8>, String> {
        self.generate(message_request(input)?, cancel)
    }

    fn suggest_conflicts(
        &self,
        input: &[&ConflictPrompt],
        cancel: &CancelToken,
    ) -> Result<Vec<u8>, String> {
        self.generate(conflict_request(input)?, cancel)
    }

    fn run_command(&self, prompt: &str, cancel: &CancelToken) -> Result<String, String> {
        String::from_utf8(self.run(prompt, None, cancel)?)
            .map_err(|_| "The connection returned invalid UTF-8.".into())
    }
}

impl AiCliSource {
    fn generate(&self, request: ModelRequest, cancel: &CancelToken) -> Result<Vec<u8>, String> {
        self.run(&request.prompt, Some(&request.schema), cancel)
    }

    fn run(
        &self,
        prompt: &str,
        schema: Option<&Value>,
        cancel: &CancelToken,
    ) -> Result<Vec<u8>, String> {
        let program = &self.0.executable;
        if !program.is_absolute()
            || (cfg!(windows)
                && !program
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
        {
            return Err(
                "Set an absolute path to the installed executable (.exe on Windows).".into(),
            );
        }
        // Keep the existing CLI login, but run outside the repository and never pass the
        // selected worktree as a working directory. The reviewed payload goes through stdin.
        let scratch = tempfile::tempdir().map_err(|_| "Could not prepare the CLI request.")?;
        let schema_path = scratch.path().join("response-schema.json");
        let output_path = scratch.path().join("response.txt");
        if let Some(schema) = schema {
            fs::write(&schema_path, schema.to_string())
                .map_err(|_| "Could not save the response schema.")?;
        }
        let spec = self.spec(scratch.path(), &schema_path, &output_path, prompt, schema);
        let output =
            desktop_platform::NativeProcess
                .run(&spec, cancel)
                .map_err(|error| match error {
                    ProcessError::Cancelled => "The request was cancelled.",
                    ProcessError::Timeout => "The connection timed out.",
                    ProcessError::OutputLimit => "The connection returned too much output.",
                    ProcessError::Spawn(_) => "Could not start the configured executable.",
                    ProcessError::Io(_) => "Could not communicate with the configured executable.",
                })?;
        if !output.status.success() {
            if self.0.cli == AiCli::Claude
                && let Ok(result) = serde_json::from_slice(&output.stdout)
                && let Some(message) = claude_error(&result)
            {
                return Err(message.into());
            }
            return Err(format!(
                "{} exited with {}. Check its saved login and CLI version.",
                self.0.cli.label(),
                output.status
            ));
        }
        let reply = match self.0.cli {
            AiCli::Codex => {
                let mut reply = Vec::new();
                fs::File::open(output_path)
                    .and_then(|file| file.take((OUTPUT_LIMIT + 1) as u64).read_to_end(&mut reply))
                    .map_err(|_| "Codex did not return a final response.")?;
                reply
            }
            AiCli::Claude => claude_reply(&output.stdout, schema.is_some())?,
            AiCli::Custom => output.stdout,
        };
        if reply.len() > OUTPUT_LIMIT || reply.iter().all(u8::is_ascii_whitespace) {
            return Err("The response was empty or exceeded the size limit.".into());
        }
        Ok(reply)
    }

    fn spec(
        &self,
        directory: &Path,
        schema_path: &Path,
        output_path: &Path,
        prompt: &str,
        schema: Option<&Value>,
    ) -> CommandSpec {
        let mut environment = Vec::new();
        let mut arguments: Vec<OsString> = match self.0.cli {
            AiCli::Codex => [
                "--ask-for-approval",
                "never",
                "--disable",
                "shell_tool",
                "--disable",
                "unified_exec",
                "--disable",
                "plugins",
                "-c",
                "web_search=\"disabled\"",
                "-c",
                "cli_auth_credentials_store=\"auto\"",
                "exec",
                "--ephemeral",
                "--ignore-user-config",
                "--ignore-rules",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "--output-last-message",
            ]
            .into_iter()
            .map(Into::into)
            .collect(),
            AiCli::Claude => [
                "--print",
                "--output-format",
                "json",
                "--no-session-persistence",
                "--safe-mode",
                "--setting-sources",
                "",
                "--tools",
                "",
                "--strict-mcp-config",
                "--mcp-config",
                r#"{"mcpServers":{}}"#,
            ]
            .into_iter()
            .map(Into::into)
            .collect(),
            AiCli::Custom => Vec::new(),
        };
        match self.0.cli {
            AiCli::Codex => {
                arguments.push(output_path.into());
                if schema.is_some() {
                    arguments.extend([OsString::from("--output-schema"), schema_path.into()]);
                }
                arguments.push("-".into());
            }
            AiCli::Claude => {
                if let Some(schema) = schema {
                    arguments.extend([OsString::from("--json-schema"), schema.to_string().into()]);
                }
            }
            AiCli::Custom => {
                if schema.is_some() {
                    environment.push(("DESKTOP_NATIVE_RESPONSE_SCHEMA".into(), schema_path.into()));
                }
            }
        }
        CommandSpec {
            program: self.0.executable.clone(),
            directory: directory.to_owned(),
            arguments,
            stdin: Some(prompt.as_bytes().to_vec()),
            environment,
            strip_environment_prefix: "GIT_",
            timeout: Duration::from_secs(120),
            output_limit: OUTPUT_LIMIT,
            diagnostic_limit: 32 * 1024,
            nul_output: false,
        }
    }
}

fn claude_reply(stdout: &[u8], structured: bool) -> Result<Vec<u8>, String> {
    let result: Value =
        serde_json::from_slice(stdout).map_err(|_| "Claude returned an invalid response.")?;
    if let Some(message) = claude_error(&result) {
        return Err(message.into());
    }
    if structured {
        return result
            .get("structured_output")
            .filter(|output| output.is_object())
            .map(|output| output.to_string().into_bytes())
            .ok_or_else(|| "Claude returned no structured response.".into());
    }
    result["result"]
        .as_str()
        .map(|text| text.as_bytes().to_vec())
        .ok_or_else(|| "Claude returned no text response.".into())
}

fn claude_error(result: &Value) -> Option<&'static str> {
    if result["is_error"] != true {
        return None;
    }
    let message = result["result"].as_str().unwrap_or_default();
    Some(if message.starts_with("Failed to authenticate:") {
        "Claude Code could not authenticate. Run claude auth login and try again."
    } else {
        "Claude could not complete the request."
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_core::parse_commit_suggestion;

    #[test]
    fn claude_structured_response_uses_the_existing_message_parser() {
        let stdout = br#"{"is_error":false,"result":"ignored","structured_output":{"title":"Update docs","description":""}}"#;
        let reply = claude_reply(stdout, true).unwrap();
        assert_eq!(
            parse_commit_suggestion(&reply).unwrap().title,
            "Update docs"
        );
        assert_eq!(claude_reply(stdout, false).unwrap(), b"ignored");
        assert!(claude_reply(br#"{"is_error":true,"result":"failed"}"#, false).is_err());
        assert!(claude_reply(br#"{"result":"missing structure"}"#, true).is_err());
    }

    #[test]
    fn claude_expired_oauth_session_reports_how_to_sign_in_again() {
        let reply = br#"{"type":"result","subtype":"success","is_error":true,"result":"Failed to authenticate: OAuth session expired and could not be refreshed"}"#;
        let expected = "Claude Code could not authenticate. Run claude auth login and try again.";
        let result = serde_json::from_slice(reply).unwrap();
        assert_eq!(claude_error(&result), Some(expected));
        assert_eq!(claude_reply(reply, false).unwrap_err(), expected);
    }

    #[test]
    fn cli_prompt_is_passed_as_data_on_standard_input() {
        let scratch = Path::new("isolated");
        let schema_file = scratch.join("schema.json");
        let reply_file = scratch.join("reply.txt");
        let schema = serde_json::json!({ "type": "object" });
        let prompt = "--not-an-option\nC:\\work trees\\my repo";
        for cli in [AiCli::Codex, AiCli::Claude, AiCli::Custom] {
            let source = AiCliSource(AiConnection {
                name: "Fixture".into(),
                cli,
                executable: "fixture.exe".into(),
            });
            let spec = source.spec(scratch, &schema_file, &reply_file, prompt, Some(&schema));
            assert_eq!(spec.stdin.as_deref(), Some(prompt.as_bytes()));
            assert_eq!(spec.directory, scratch);
            let has_arg = |arg: &str| spec.arguments.iter().any(|actual| actual == arg);
            match cli {
                AiCli::Codex => assert!(
                    has_arg("--output-schema")
                        && has_arg("read-only")
                        && has_arg("cli_auth_credentials_store=\"auto\"")
                ),
                AiCli::Claude => {
                    assert!(has_arg("--json-schema") && has_arg("--strict-mcp-config"))
                }
                AiCli::Custom => assert_eq!(spec.environment[0].1, schema_file.as_os_str()),
            }
        }
    }
}
