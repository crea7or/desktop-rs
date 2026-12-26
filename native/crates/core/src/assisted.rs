//! Data-only validation for proposals bound to a frozen assisted-commit selection.
use crate::{Change, CommitAttribution, CommitBasis, PartialSelection, StagedBasis};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt,
    num::NonZeroU32,
    path::PathBuf,
};

const MAX_RESPONSE_BYTES: usize = 256 * 1024;
pub const MAX_ASSISTED_PATHS: usize = 64;
pub const MAX_ASSISTED_CONTENT_BYTES: usize = 96 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopilotConfiguration {
    pub account: String,
    pub runtime: PathBuf,
    pub model: Option<String>,
    #[serde(default)]
    pub endpoint: Option<String>,
}

impl CopilotConfiguration {
    pub fn storage_key(&self) -> String {
        format!(
            "{}\n{}",
            self.account.to_ascii_lowercase(),
            self.endpoint.as_deref().unwrap_or_default()
        )
    }
}

pub trait ManagedCopilot: Send + Sync {
    fn configure(
        &self,
        settings: &CopilotConfiguration,
        credential: Option<crate::Secret>,
    ) -> Result<std::sync::Arc<dyn AssistedProposalSource>, String>;
    fn remove_credential(&self, settings: &CopilotConfiguration) -> Result<(), String>;
}

pub trait AssistedProposalSource: Send + Sync {
    fn label(&self) -> &str;
    fn sends_content(&self) -> bool;
    fn propose(
        &self,
        input: &AssistedProposalInput,
        cancel: &crate::CancelToken,
    ) -> Result<Vec<u8>, String>;

    fn supports_quota(&self) -> bool {
        false
    }

    fn quota(&self, _cancel: &crate::CancelToken) -> Result<Vec<CopilotQuota>, String> {
        Err("Quota is unavailable for this provider.".into())
    }

    fn suggest_message(
        &self,
        _input: &AssistedProposalInput,
        _cancel: &crate::CancelToken,
    ) -> Result<Vec<u8>, String> {
        Err("Commit message suggestions are unavailable.".into())
    }

    fn suggest_conflicts(
        &self,
        _input: &[&crate::ConflictPrompt],
        _cancel: &crate::CancelToken,
    ) -> Result<Vec<u8>, String> {
        Err("Multi-file conflict suggestions are unavailable.".into())
    }

    fn run_command(&self, _prompt: &str, _cancel: &crate::CancelToken) -> Result<String, String> {
        Err("Custom commands are unavailable for this connection.".into())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AiCli {
    #[default]
    Codex,
    Claude,
    Custom,
}

impl AiCli {
    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex CLI",
            Self::Claude => "Claude Code",
            Self::Custom => "Custom executable",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiConnection {
    pub name: String,
    pub cli: AiCli,
    pub executable: PathBuf,
}

pub type ConnectAiCli = std::sync::Arc<
    dyn Fn(&AiConnection) -> std::sync::Arc<dyn AssistedProposalSource> + Send + Sync,
>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiCommand {
    pub name: String,
    #[serde(flatten)]
    pub target: CommandTarget,
    #[serde(default = "default_show_output")]
    pub show_output: bool,
}

fn default_show_output() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CommandTarget {
    Local {
        program: PathBuf,
        arguments: Vec<String>,
        #[serde(default)]
        interactive_terminal: bool,
    },
    Ai {
        connection: String,
        prompt: String,
    },
}

impl CommandTarget {
    pub fn uses_selected_path(&self) -> bool {
        let uses_it = |value: &str| value.contains("{{selected_path}}");
        match self {
            Self::Ai { prompt, .. } => uses_it(prompt),
            Self::Local { arguments, .. } => arguments.iter().any(|argument| uses_it(argument)),
        }
    }
}

pub fn expand_command_template(
    template: &str,
    repository: Option<&std::path::Path>,
    selected: Option<&str>,
) -> Result<String, &'static str> {
    const REPO: &str = "{{repo_path}}";
    const FILE: &str = "{{selected_path}}";
    let mut result = String::new();
    let mut remaining = template;
    while let Some(start) = remaining.find("{{") {
        result.push_str(&remaining[..start]);
        remaining = &remaining[start..];
        if let Some(rest) = remaining.strip_prefix(REPO) {
            let path = repository.ok_or("Open a repository to run this command.")?;
            result.push_str(&path.to_string_lossy());
            remaining = rest;
        } else if let Some(rest) = remaining.strip_prefix(FILE) {
            result.push_str(selected.ok_or("Select exactly one file to run this command.")?);
            remaining = rest;
        } else {
            result.push_str("{{");
            remaining = &remaining[2..];
        }
    }
    result.push_str(remaining);
    Ok(result)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiCommands {
    pub connections: Vec<AiConnection>,
    pub commands: Vec<AiCommand>,
    pub assisted_connection: Option<String>,
}

impl AiCommands {
    pub fn connection(&self, name: &str) -> Option<&AiConnection> {
        self.connections
            .iter()
            .find(|connection| connection.name == name)
    }
}

#[cfg(test)]
#[test]
fn command_paths_expand_only_when_explicitly_requested() {
    let repository = std::path::Path::new("work trees/example");
    let prompt = "Explain {{selected_path}}";
    assert_eq!(
        expand_command_template(prompt, Some(repository), Some("docs/{{repo_path}}.md")).unwrap(),
        "Explain docs/{{repo_path}}.md"
    );
    assert!(expand_command_template(prompt, Some(repository), None).is_err());
    let prompt = "Check {{repo_path}} and {{selected_path}}";
    assert!(expand_command_template(prompt, None, Some("src/lib.rs")).is_err());
    assert_eq!(
        expand_command_template(prompt, Some(repository), Some("src/lib.rs")).unwrap(),
        "Check work trees/example and src/lib.rs"
    );
}

#[cfg(test)]
#[test]
fn saved_ai_commands_keep_their_target_and_output_setting() {
    let command: AiCommand =
        serde_json::from_str(r#"{"name":"Explain","connection":"Claude","prompt":"Explain"}"#)
            .unwrap();
    assert!(command.show_output);
    assert!(matches!(command.target, CommandTarget::Ai { .. }));
    let command = AiCommand {
        name: "Inspect".into(),
        target: CommandTarget::Local {
            program: PathBuf::from("git"),
            arguments: vec!["show".into(), "path with spaces".into(), String::new()],
            interactive_terminal: true,
        },
        show_output: false,
    };
    let json = serde_json::to_string(&command).unwrap();
    assert_eq!(serde_json::from_str::<AiCommand>(&json).unwrap(), command);
    let legacy: AiCommand =
        serde_json::from_str(r#"{"name":"Git","program":"git","arguments":["status"]}"#).unwrap();
    assert!(matches!(
        legacy.target,
        CommandTarget::Local {
            interactive_terminal: false,
            ..
        }
    ));
}

pub struct CopilotQuota {
    pub category: String,
    pub remaining_percent: Option<u8>,
}

/// The entire planner input. Git paths, diffs used for apply, credentials and
/// repository identifiers stay in host-owned state.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistedProposalInput {
    pub snapshot_id: String,
    pub units: Vec<AssistedProposalUnit>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistedProposalUnit {
    pub id: String,
    pub change: String,
    pub selected_diff: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_lines: Option<NonZeroU32>,
}

pub struct AssistedCapture {
    pub units: Vec<AssistedProposalUnit>,
    pub basis: CommitBasis,
    pub index: StagedBasis,
    pub split_candidates: Vec<Option<PartialSelection>>,
    pub context: Option<StagedBasis>,
}

pub struct AssistedSelectedPath {
    pub change: Change,
    pub partial: Option<PartialSelection>,
}

pub struct AssistedCommitBatch {
    pub attribution: CommitAttribution,
    pub sign_off: bool,
    pub selection: Vec<AssistedSelectedPath>,
    pub basis: CommitBasis,
    pub index: StagedBasis,
    pub plan: ReviewableAssistedPlan,
    pub split_candidates: Vec<Option<PartialSelection>>,
    pub context: Option<StagedBasis>,
}

pub fn assisted_unit_id(position: usize) -> String {
    format!("change-{}", position + 1)
}

pub struct AssistedSelectionUnit<'a> {
    pub id: &'a str,
    pub changed_lines: Option<NonZeroU32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AssistedPlanningMode {
    Split,
    SingleCommit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssistedPlanError {
    InvalidSelection,
    ResponseTooLarge,
    MalformedResponse,
    SnapshotChanged,
    InvalidMessage,
    InvalidGroups,
    UnknownUnit,
    DuplicateCoverage,
    InvalidLineRange,
    IncompleteCoverage,
}

impl fmt::Display for AssistedPlanError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::InvalidSelection => "Select a valid, nonempty set of changes first.",
            Self::ResponseTooLarge => "The assisted plan exceeds the response limit.",
            Self::MalformedResponse => "The provider returned a malformed assisted plan.",
            Self::SnapshotChanged => "The assisted plan belongs to a different selection.",
            Self::InvalidMessage => "Every proposed commit needs a valid, single-line title.",
            Self::InvalidGroups => "The provider returned an invalid set of commit groups.",
            Self::UnknownUnit => "The assisted plan references an unknown selected change.",
            Self::DuplicateCoverage => "The assisted plan assigns the same change more than once.",
            Self::InvalidLineRange => {
                "A proposed range includes lines outside the selected change."
            }
            Self::IncompleteCoverage => "The assisted plan omits part of the selected changes.",
        })
    }
}

impl std::error::Error for AssistedPlanError {}

#[derive(Debug, PartialEq, Eq)]
pub enum AssistedPlanDecision {
    Review(ReviewableAssistedPlan),
    Uncertain(AssistedCommitMessage),
}

/// Provider text and selection references for review. Git tree verification is separate.
#[derive(Debug, PartialEq, Eq)]
pub struct ReviewableAssistedPlan {
    snapshot_id: String,
    groups: Vec<AssistedCommitGroup>,
}

impl ReviewableAssistedPlan {
    pub fn single_commit(
        snapshot_id: String,
        units: Vec<String>,
        message: AssistedCommitMessage,
    ) -> Result<Self, AssistedPlanError> {
        let distinct = units.iter().collect::<HashSet<_>>();
        if snapshot_id.trim().is_empty()
            || units.is_empty()
            || units.len() > MAX_ASSISTED_PATHS
            || distinct.len() != units.len()
            || units.iter().any(|unit| unit.trim().is_empty())
        {
            return Err(AssistedPlanError::InvalidSelection);
        }
        let message = crate::assisted::message(message.title, message.description)?;
        Ok(Self {
            snapshot_id,
            groups: vec![AssistedCommitGroup {
                message,
                whole_changes: units,
                partial_changes: Vec::new(),
            }],
        })
    }

    pub fn snapshot_id(&self) -> &str {
        &self.snapshot_id
    }

    pub fn groups(&self) -> &[AssistedCommitGroup] {
        &self.groups
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct AssistedCommitMessage {
    pub title: String,
    pub description: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct AssistedCommitGroup {
    pub message: AssistedCommitMessage,
    pub whole_changes: Vec<String>,
    pub partial_changes: Vec<AssistedPartialChange>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AssistedPartialChange {
    pub change_id: String,
    pub line_ranges: Vec<AssistedLineRange>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AssistedLineRange {
    pub from: u32,
    pub to: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    result: Proposal,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Proposal {
    snapshot_id: String,
    kind: Kind,
    title: Option<String>,
    description: Option<String>,
    #[serde(default)]
    commits: Vec<Group>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    Plan,
    UncertainBoundaries,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Group {
    title: String,
    description: Option<String>,
    #[serde(default)]
    change_ids: Vec<String>,
    #[serde(default)]
    partial_changes: Vec<AssistedPartialChange>,
}

struct Coverage {
    available: Option<NonZeroU32>,
    whole: bool,
    ranges: BTreeMap<u32, u32>,
    covered_lines: u32,
}

impl Coverage {
    fn add_range(&mut self, range: &AssistedLineRange) -> Result<(), AssistedPlanError> {
        let max = self
            .available
            .ok_or(AssistedPlanError::InvalidLineRange)?
            .get();
        if range.from == 0 || range.to < range.from || range.to > max {
            return Err(AssistedPlanError::InvalidLineRange);
        }
        if self
            .ranges
            .range(..=range.to)
            .next_back()
            .is_some_and(|(_, end)| *end >= range.from)
        {
            return Err(AssistedPlanError::DuplicateCoverage);
        }
        self.ranges.insert(range.from, range.to);
        self.covered_lines += range.to - range.from + 1;
        Ok(())
    }

    fn complete(&self) -> bool {
        self.whole
            || self
                .available
                .is_some_and(|total| self.covered_lines == total.get())
    }
}

/// Parse the structured response against the host-owned selection.
/// Only known whole changes or inclusive, numbered changed lines can be assigned.
pub fn validate_assisted_plan(
    snapshot_id: &str,
    units: &[AssistedSelectionUnit<'_>],
    mode: AssistedPlanningMode,
    response: &[u8],
) -> Result<AssistedPlanDecision, AssistedPlanError> {
    use AssistedPlanError::*;
    if snapshot_id.trim().is_empty() || units.is_empty() {
        return Err(InvalidSelection);
    }
    let mut units_by_id = HashMap::with_capacity(units.len());
    let mut maximum_groups = 0u64;
    for unit in units {
        let coverage = Coverage {
            available: unit.changed_lines,
            whole: false,
            ranges: BTreeMap::new(),
            covered_lines: 0,
        };
        if unit.id.trim().is_empty() || units_by_id.insert(unit.id, coverage).is_some() {
            return Err(InvalidSelection);
        }
        maximum_groups = maximum_groups
            .saturating_add(unit.changed_lines.map_or(1, |count| u64::from(count.get())));
    }
    if response.len() > MAX_RESPONSE_BYTES {
        return Err(ResponseTooLarge);
    }
    let Envelope { result } = serde_json::from_slice(response).map_err(|_| MalformedResponse)?;
    if result.snapshot_id != snapshot_id {
        return Err(SnapshotChanged);
    }
    if matches!(result.kind, Kind::UncertainBoundaries) {
        if !result.commits.is_empty() {
            return Err(InvalidGroups);
        }
        return Ok(AssistedPlanDecision::Uncertain(message(
            result.title.ok_or(InvalidMessage)?,
            result.description,
        )?));
    }
    if result.title.is_some_and(|title| !title.is_empty())
        || result
            .description
            .is_some_and(|description| !description.is_empty())
        || result.commits.is_empty()
        || result.commits.len() as u64 > maximum_groups.min(MAX_ASSISTED_PATHS as u64)
        || (mode == AssistedPlanningMode::SingleCommit && result.commits.len() != 1)
    {
        return Err(InvalidGroups);
    }

    let mut groups = Vec::with_capacity(result.commits.len());
    for group in result.commits {
        if group.change_ids.is_empty() && group.partial_changes.is_empty() {
            return Err(InvalidGroups);
        }
        let message = message(group.title, group.description)?;
        for id in &group.change_ids {
            let unit = units_by_id.get_mut(id.as_str()).ok_or(UnknownUnit)?;
            if unit.whole || !unit.ranges.is_empty() {
                return Err(DuplicateCoverage);
            }
            unit.whole = true;
        }
        let mut partials = HashSet::new();
        for partial in &group.partial_changes {
            let unit = units_by_id
                .get_mut(partial.change_id.as_str())
                .ok_or(UnknownUnit)?;
            if unit.whole || !partials.insert(&partial.change_id) {
                return Err(DuplicateCoverage);
            }
            if partial.line_ranges.is_empty() {
                return Err(InvalidLineRange);
            }
            for range in &partial.line_ranges {
                unit.add_range(range)?;
            }
        }
        groups.push(AssistedCommitGroup {
            message,
            whole_changes: group.change_ids,
            partial_changes: group.partial_changes,
        });
    }
    if !units_by_id.values().all(Coverage::complete) {
        return Err(IncompleteCoverage);
    }
    Ok(AssistedPlanDecision::Review(ReviewableAssistedPlan {
        snapshot_id: result.snapshot_id,
        groups,
    }))
}

pub(crate) fn message(
    title: String,
    description: Option<String>,
) -> Result<AssistedCommitMessage, AssistedPlanError> {
    if title.trim().is_empty()
        || title
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
        || description.as_ref().is_some_and(|body| body.contains('\0'))
    {
        return Err(AssistedPlanError::InvalidMessage);
    }
    Ok(AssistedCommitMessage { title, description })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn selection() -> [AssistedSelectionUnit<'static>; 2] {
        [
            AssistedSelectionUnit {
                id: "u1",
                changed_lines: NonZeroU32::new(4),
            },
            AssistedSelectionUnit {
                id: "u2",
                changed_lines: None,
            },
        ]
    }

    fn proposal() -> Value {
        json!({"result":{"kind":"plan","snapshotId":"snapshot-1","title":"","description":"","commits":[
            {"title":"Review first part","changeIds":["u2"],"partialChanges":[{"changeId":"u1","lineRanges":[{"from":1,"to":2}]}]},
            {"title":"Review remaining lines","partialChanges":[{"changeId":"u1","lineRanges":[{"from":3,"to":4}]}]}
        ]}})
    }

    fn validate(
        value: &Value,
        mode: AssistedPlanningMode,
    ) -> Result<AssistedPlanDecision, AssistedPlanError> {
        validate_assisted_plan(
            "snapshot-1",
            &selection(),
            mode,
            &serde_json::to_vec(value).unwrap(),
        )
    }

    #[test]
    fn ordered_groups_cover_whole_units_and_disjoint_changed_lines_exactly() {
        let decision = validate(&proposal(), AssistedPlanningMode::Split).unwrap();
        let AssistedPlanDecision::Review(plan) = decision else {
            panic!("Expected a plan review");
        };
        assert_eq!(plan.snapshot_id(), "snapshot-1");
        assert_eq!(plan.groups().len(), 2);
        assert_eq!(plan.groups()[0].whole_changes, ["u2"]);
        assert_eq!(plan.groups()[1].partial_changes[0].line_ranges[0].from, 3);
        assert_eq!(
            validate(&proposal(), AssistedPlanningMode::SingleCommit),
            Err(AssistedPlanError::InvalidGroups)
        );
    }

    #[test]
    fn stale_unknown_and_incomplete_proposals_never_reach_review() {
        let mut value = proposal();
        value["result"]["snapshotId"] = json!("other-snapshot");
        assert_eq!(
            validate(&value, AssistedPlanningMode::Split),
            Err(AssistedPlanError::SnapshotChanged)
        );

        let mut value = proposal();
        value["result"]["commits"][0]["changeIds"] = json!(["invented"]);
        assert_eq!(
            validate(&value, AssistedPlanningMode::Split),
            Err(AssistedPlanError::UnknownUnit)
        );

        let mut value = proposal();
        value["result"]["commits"][1]["partialChanges"][0]["lineRanges"][0]["from"] = json!(4);
        assert_eq!(
            validate(&value, AssistedPlanningMode::Split),
            Err(AssistedPlanError::IncompleteCoverage)
        );
    }

    #[test]
    fn rejects_overlapping_out_of_range_and_executable_properties() {
        let mut value = proposal();
        value["result"]["commits"][1]["partialChanges"][0]["lineRanges"][0]["from"] = json!(2);
        assert_eq!(
            validate(&value, AssistedPlanningMode::Split),
            Err(AssistedPlanError::DuplicateCoverage)
        );

        let mut value = proposal();
        value["result"]["commits"][1]["partialChanges"][0]["lineRanges"][0]["to"] = json!(5);
        assert_eq!(
            validate(&value, AssistedPlanningMode::Split),
            Err(AssistedPlanError::InvalidLineRange)
        );

        let mut value = proposal();
        value["result"]["commits"][0]["shellCommand"] = json!("git commit");
        assert_eq!(
            validate(&value, AssistedPlanningMode::Split),
            Err(AssistedPlanError::MalformedResponse)
        );

        let mut value = proposal();
        value["result"]["commits"][0]["title"] = json!("line one\nline two");
        assert_eq!(
            validate(&value, AssistedPlanningMode::Split),
            Err(AssistedPlanError::InvalidMessage)
        );
    }

    #[test]
    fn uncertainty_supplies_text_and_cannot_carry_commit_groups() {
        let mut value = json!({"result":{"kind":"uncertain-boundaries","snapshotId":"snapshot-1","title":"Cover all changes","description":"Review this draft."}});
        let decision = validate(&value, AssistedPlanningMode::Split).unwrap();
        assert!(
            matches!(decision, AssistedPlanDecision::Uncertain(message) if message.title == "Cover all changes")
        );
        value["result"]["commits"] = proposal()["result"]["commits"].clone();
        assert_eq!(
            validate(&value, AssistedPlanningMode::Split),
            Err(AssistedPlanError::InvalidGroups)
        );
        assert_eq!(
            validate_assisted_plan(
                "snapshot-1",
                &selection(),
                AssistedPlanningMode::Split,
                &vec![b'a'; MAX_RESPONSE_BYTES + 1]
            ),
            Err(AssistedPlanError::ResponseTooLarge)
        );
        assert_eq!(
            validate_assisted_plan("snapshot-1", &[], AssistedPlanningMode::Split, b"{}"),
            Err(AssistedPlanError::InvalidSelection)
        );
    }
}
