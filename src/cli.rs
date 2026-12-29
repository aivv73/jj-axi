use clap::error::ErrorKind;
use clap::{ArgAction, Parser, Subcommand, ValueEnum};

const DIFF_HELP: &str = r#"Print a bounded structured diff.

For split, move, or partition, first run:
  jj-axi diff <change> --hunks

The response includes one immutable snapshot commit ID and canonical post-image
path/lines selectors. Copy those values unchanged. Do not derive line ranges
from rendered patch text; selectors never snap to nearby content. Hunk inventory
reads at most 1 MiB per file and 8 MiB in aggregate; skipped_paths reports
materialization_limit when that ceiling is reached. Use --full only when the
complete patch body is required; it does not remove hunk-inventory limits.

Example:
  jj-axi diff @ --hunks"#;

const SPLIT_HELP: &str = r#"Route exact selected hunks from one change into a new described change.

First run `jj-axi diff <change> --hunks`, then copy the full snapshot commit ID
into --source-commit-id and returned path/lines selectors unchanged into --hunks.
Separate multiple selectors with commas. Use N-0 exactly as returned for
deletion-only boundaries. Stale, partial, duplicate, binary, or unsupported
selections fail before history mutation. Selection has the same 1 MiB-per-file
and 8 MiB-aggregate materialization ceiling as hunk inventory.

Example:
  jj-axi split @ --source-commit-id <full-id> --hunks 'src/lib.rs:12-18,tests/lib.rs:8-14' --into 'extract parser'"#;

const MOVE_HELP: &str = r#"Move exact selected hunks between two existing changes.

First run `jj-axi diff <source> --hunks`, then copy the full snapshot commit ID
into --source-commit-id and returned path/lines selectors unchanged into --hunks.
Use move only when both source and destination already exist; use split to create
a new destination. Selectors never snap, and invalid or stale selections fail
before history mutation. Selection has the same 1 MiB-per-file and 8 MiB-
aggregate materialization ceiling as hunk inventory.

Example:
  jj-axi move --from <source> --to <destination> --source-commit-id <full-id> --hunks 'src/lib.rs:12-18'"#;

const PARTITION_HELP: &str = r#"Atomically split one source change into multiple ordered changes.

First run `jj-axi diff <change> --hunks`. Build the manifest from that one
response, copying the full snapshot.commit_id and canonical path/lines selectors
unchanged. Pipe the manifest through stdin so writing it cannot stale the source:

  cat partition.json | jj-axi partition <change> --spec-file - --dry-run --details
  cat partition.json | jj-axi partition <change> --spec-file -

Manifest shape:
  {
    "schema_version": 1,
    "source_commit_id": "<full snapshot commit id>",
    "parts": [
      {"description": "first", "hunks": [{"path": "src/a.rs", "lines": "12-18"}]},
      {"description": "second", "hunks": [{"path": "src/b.rs", "lines": "7-9"}]}
    ],
    "remainder": {"destination": "working_copy"}
  }

Parts are ordered oldest to newest. Remainder destination must be one of:
  working_copy     route unfinished content to the invoking working-copy change
  remaining_change create a separate remainder change
  require_empty    reject any unassigned or unsupported content

Inspect a --details dry-run unless every assignment is mechanically obvious.
The source commit guard rejects stale plans. Apply is one operation and one undo
boundary; rewrite conflicts are returned as successful structured state.
Assignments exceeding the 1 MiB-per-file or 8 MiB-aggregate materialization
ceiling are rejected before mutation."#;

const ABSORB_HELP: &str = r#"Infer destinations and absorb eligible working-copy changes into mutable ancestors.

Always preview first. The dry-run reports planned destinations, ambiguous
insertions, conflicts, symlinks, new files, and other skipped content without
mutating history. Review that structured plan before applying.

Example:
  jj-axi absorb --dry-run
  jj-axi absorb"#;

const REORDER_HELP: &str = r#"Reorder a contiguous linear stack without an editor.

Pass every selected change exactly once, ordered from oldest to newest. The
selection must have a supported linear shape; omitted side descendants are
rebased. Unsupported or ambiguous topology fails rather than guessing. Rewrite
conflicts are returned as structured successful state.

Example:
  jj-axi reorder --sequence '<oldest>,<middle>,<newest>'"#;

const SQUASH_HELP: &str = r#"Move all content from one change into another and abandon the emptied source.

This is full-content squash, not selective hunk routing. Use move for selected
hunks. Without --into, the source must have exactly one parent. When both source
and destination descriptions are non-empty, provide --message so no editor or
implicit description concatenation is needed.

Example:
  jj-axi squash <source> --into <destination> --message 'combined change'"#;

const ABANDON_HELP: &str = r#"Remove one visible change and reparent its descendants without an editor.

Abandon rewrites descendants through normal Jujutsu semantics; it does not
reverse pushes or other external effects. Local bookmarks and the invoking
working-copy change are updated explicitly and reported in the structured
result. A retry is treated as unchanged only when operation history proves the
same change was already abandoned.

Example:
  jj-axi abandon <change>"#;

const OPERATIONS_HELP: &str = r#"Inspect the bounded repository operation graph without mutating it.

The response classifies user-visible mutations, synchronization-only operations,
prior undo operations, and foundation operations, and reports undo eligibility.
Use the returned operation IDs with `jj-axi undo --to <operation-id>`.

Example:
  jj-axi operations --limit 20"#;

const UNDO_HELP: &str = r#"Restore repository state through the operation log.

Without --to, undo reverses the latest user-visible repository mutation while
preserving newer synchronized working-copy content. It skips synchronization-only
and prior undo operations. Divergent operation history requires an explicit
reachable target. Foundation operations cannot be removed. Undo is local and
does not reverse pushes or other external effects.

Examples:
  jj-axi undo
  jj-axi undo --to <operation-id>"#;

const FINISH_HELP: &str = r#"Validate local readiness and optionally publish one exact bookmark.

`finish <change>` validates local readiness. `finish <change> --bookmark <name>`
requests remote publication: it creates or fast-forwards that exact bookmark and
pushes only that name. For local-only placement, use
`jj-axi bookmark set <name> --to <change>` instead. finish never invents a
bookmark or infers one from context.

When --message is omitted, the stored description must be non-empty. Description
and bookmark updates are one local operation committed before push. A push
failure returns a structured partial result and retains that local desired state.
Inspect partial state before retrying. Use --remote to select an explicit
publication remote. Otherwise the publication remote is git.push,
otherwise the sole configured remote, otherwise origin.

Examples:
  jj-axi finish <change>
  jj-axi finish <change> --bookmark feature-name
  jj-axi finish <change> --bookmark feature-name --remote origin"#;

const BOOKMARK_PUSH_HELP: &str = r#"Publish one existing local bookmark with readiness and lease protection.

The command pushes only the exact supplied name and never creates or guesses a
bookmark. Use --remote to select an explicit publication remote. A failed push
may return structured partial state; inspect it before retrying. Repeating the
command is safe when the remote already matches.

Example:
  jj-axi bookmark push feature-name --remote origin"#;

#[derive(Debug)]
pub enum ParsedCli {
    Help(clap::Error),
    Command(CommandInput),
    InvalidArgument {
        argument: &'static str,
        constraint: &'static str,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CommandInput {
    New {
        message: Option<String>,
    },
    Describe {
        change: String,
        message: String,
    },
    Checkpoint {
        message: String,
    },
    Finish {
        change: String,
        message: Option<String>,
        bookmark: Option<String>,
        remote: Option<String>,
    },
    Inspect,
    Log {
        limit: usize,
        conflicted: bool,
        fields: Vec<LogField>,
    },
    Show {
        change: String,
        full: bool,
    },
    Diff {
        change: Option<String>,
        full: bool,
        hunks: bool,
    },
    Partition {
        change: String,
        spec_file: String,
        dry_run: bool,
        details: bool,
    },
    Split {
        change: String,
        source_commit_id: String,
        hunks: Vec<HunkSpec>,
        into: String,
    },
    Move {
        from: String,
        to: String,
        source_commit_id: String,
        hunks: Vec<HunkSpec>,
    },
    Absorb {
        dry_run: bool,
    },
    Reorder {
        sequence: Vec<String>,
    },
    Operations {
        limit: usize,
    },
    Undo {
        to: Option<String>,
    },
    BookmarkList {
        limit: usize,
        after: Option<String>,
        name: Option<String>,
    },
    BookmarkSet {
        name: String,
        target: String,
        allow_backwards: bool,
    },
    BookmarkPush {
        name: String,
        remote: Option<String>,
    },
    PrStatus {
        number: u64,
        repository: Option<String>,
    },
    Bootstrap,
    Skill {
        full: bool,
        output: Option<String>,
        force: bool,
    },
    Squash {
        change: String,
        destination: Option<String>,
        message: Option<String>,
    },
    Abandon {
        change: String,
    },
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct HunkSpec {
    pub path: String,
    pub lines: HunkRange,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum HunkRange {
    Lines { start: u32, end: u32 },
    Deletion { at: u32 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum LogField {
    #[value(name = "commit_id")]
    CommitId,
    #[value(name = "parent_commit_ids")]
    ParentCommitIds,
}

#[derive(Parser)]
#[command(
    disable_help_subcommand = true,
    version,
    about = "Machine-first Jujutsu companion for non-trivial history editing"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    New {
        #[arg(long)]
        message: Option<String>,
    },
    Describe {
        change: String,
        #[arg(long)]
        message: String,
    },
    Checkpoint {
        #[arg(long)]
        message: String,
    },
    #[command(long_about = FINISH_HELP)]
    Finish {
        change: String,
        #[arg(long)]
        message: Option<String>,
        #[arg(long)]
        bookmark: Option<String>,
        #[arg(long)]
        remote: Option<String>,
    },
    /// Print a structured snapshot of the current repository state.
    Inspect,
    Log {
        #[arg(long, default_value_t = 20, value_parser = parse_limit)]
        limit: usize,
        #[arg(long)]
        conflicted: bool,
        #[arg(long, value_delimiter = ',', action = ArgAction::Append)]
        fields: Vec<LogField>,
    },
    Show {
        change: String,
        #[arg(long)]
        full: bool,
    },
    #[command(long_about = DIFF_HELP)]
    Diff {
        change: Option<String>,
        #[arg(long)]
        full: bool,
        #[arg(long)]
        hunks: bool,
    },
    #[command(long_about = PARTITION_HELP)]
    Partition {
        change: String,
        #[arg(long = "spec-file")]
        spec_file: String,
        #[arg(long = "dry-run")]
        dry_run: bool,
        #[arg(long)]
        details: bool,
    },
    #[command(long_about = SPLIT_HELP)]
    Split {
        change: String,
        #[arg(long = "source-commit-id")]
        source_commit_id: String,
        #[arg(long)]
        hunks: String,
        #[arg(long = "into")]
        into: String,
    },
    #[command(long_about = MOVE_HELP)]
    Move {
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
        #[arg(long = "source-commit-id")]
        source_commit_id: String,
        #[arg(long)]
        hunks: String,
    },
    #[command(long_about = ABSORB_HELP)]
    Absorb {
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    #[command(long_about = REORDER_HELP)]
    Reorder {
        #[arg(long)]
        sequence: String,
    },
    #[command(long_about = SQUASH_HELP)]
    Squash {
        change: String,
        #[arg(long = "into")]
        destination: Option<String>,
        #[arg(long)]
        message: Option<String>,
    },
    #[command(long_about = ABANDON_HELP)]
    Abandon { change: String },
    #[command(long_about = OPERATIONS_HELP)]
    Operations {
        #[arg(long, default_value_t = 20, value_parser = parse_limit)]
        limit: usize,
    },
    #[command(long_about = UNDO_HELP)]
    Undo {
        #[arg(long)]
        to: Option<String>,
    },
    Bookmark {
        #[command(subcommand)]
        command: BookmarkCommand,
    },
    Pr {
        #[command(subcommand)]
        command: PrCommand,
    },
    /// Print or install the full canonical agent skill.
    Skill {
        /// Print the detailed agent reference instead of the operational skill.
        #[arg(long, conflicts_with = "output")]
        full: bool,
        /// Install the skill atomically at this path instead of printing it.
        #[arg(long)]
        output: Option<String>,
        /// Replace differing existing content. Requires --output.
        #[arg(long, requires = "output")]
        force: bool,
    },
    /// Compatibility setup commands.
    Setup {
        #[command(subcommand)]
        command: SetupCommand,
    },
}

#[derive(Subcommand)]
enum SetupCommand {
    Skill {
        #[arg(long)]
        output: String,
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum PrCommand {
    Status {
        #[arg(value_parser = parse_positive_u64)]
        number: u64,
        #[arg(long = "repo")]
        repository: Option<String>,
    },
}

#[derive(Subcommand)]
enum BookmarkCommand {
    List {
        #[arg(long, default_value_t = 100, value_parser = parse_limit)]
        limit: usize,
        #[arg(long)]
        after: Option<String>,
        #[arg(long)]
        name: Option<String>,
    },
    Set {
        name: String,
        #[arg(long = "to")]
        target: String,
        #[arg(long = "allow-backwards")]
        allow_backwards: bool,
    },
    #[command(long_about = BOOKMARK_PUSH_HELP)]
    Push {
        name: String,
        #[arg(long)]
        remote: Option<String>,
    },
}

pub fn parse<I, T>(args: I) -> ParsedCli
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    match Cli::try_parse_from(args) {
        Ok(Cli { command: None }) => ParsedCli::Command(CommandInput::Bootstrap),
        Ok(Cli {
            command: Some(command),
        }) => ParsedCli::Command(match command {
            Command::New { message } => CommandInput::New { message },
            Command::Describe { change, message } => CommandInput::Describe { change, message },
            Command::Checkpoint { message } => CommandInput::Checkpoint { message },
            Command::Finish {
                change,
                message,
                bookmark,
                remote,
            } => CommandInput::Finish {
                change,
                message,
                bookmark,
                remote,
            },
            Command::Inspect => CommandInput::Inspect,
            Command::Log {
                limit,
                conflicted,
                fields,
            } => CommandInput::Log {
                limit,
                conflicted,
                fields,
            },
            Command::Show { change, full } => CommandInput::Show { change, full },
            Command::Diff {
                change,
                full,
                hunks,
            } => CommandInput::Diff {
                change,
                full,
                hunks,
            },
            Command::Partition {
                change,
                spec_file,
                dry_run,
                details,
            } => CommandInput::Partition {
                change,
                spec_file,
                dry_run,
                details,
            },
            Command::Split {
                change,
                source_commit_id,
                hunks,
                into,
            } => match parse_hunk_specs(&hunks) {
                Ok(hunks) => CommandInput::Split {
                    change,
                    source_commit_id,
                    hunks,
                    into,
                },
                Err(()) => {
                    return ParsedCli::InvalidArgument {
                        argument: "hunks",
                        constraint: "post_image_hunk_spec",
                    };
                }
            },
            Command::Move {
                from,
                to,
                source_commit_id,
                hunks,
            } => match parse_hunk_specs(&hunks) {
                Ok(hunks) => CommandInput::Move {
                    from,
                    to,
                    source_commit_id,
                    hunks,
                },
                Err(()) => {
                    return ParsedCli::InvalidArgument {
                        argument: "hunks",
                        constraint: "post_image_hunk_spec",
                    };
                }
            },
            Command::Absorb { dry_run } => CommandInput::Absorb { dry_run },
            Command::Squash {
                change,
                destination,
                message,
            } => CommandInput::Squash {
                change,
                destination,
                message,
            },
            Command::Abandon { change } => CommandInput::Abandon { change },
            Command::Reorder { sequence } => match parse_reorder_sequence(&sequence) {
                Ok(sequence) => CommandInput::Reorder { sequence },
                Err(()) => {
                    return ParsedCli::InvalidArgument {
                        argument: "sequence",
                        constraint: "at_least_two_revisions_oldest_to_newest",
                    };
                }
            },
            Command::Operations { limit } => CommandInput::Operations { limit },
            Command::Undo { to } => CommandInput::Undo { to },
            Command::Bookmark {
                command: BookmarkCommand::List { limit, after, name },
            } => {
                if after.is_some() && name.is_some() {
                    return ParsedCli::InvalidArgument {
                        argument: "after",
                        constraint: "cannot_combine_with_name",
                    };
                }
                CommandInput::BookmarkList { limit, after, name }
            }
            Command::Bookmark {
                command:
                    BookmarkCommand::Set {
                        name,
                        target,
                        allow_backwards,
                    },
            } => CommandInput::BookmarkSet {
                name,
                target,
                allow_backwards,
            },
            Command::Bookmark {
                command: BookmarkCommand::Push { name, remote },
            } => CommandInput::BookmarkPush { name, remote },
            Command::Pr {
                command: PrCommand::Status { number, repository },
            } => CommandInput::PrStatus { number, repository },
            Command::Skill {
                full,
                output,
                force,
            } => CommandInput::Skill {
                full,
                output,
                force,
            },
            Command::Setup {
                command: SetupCommand::Skill { output, force },
            } => CommandInput::Skill {
                full: false,
                output: Some(output),
                force,
            },
        }),
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            ParsedCli::Help(error)
        }
        Err(_) => ParsedCli::InvalidArgument {
            argument: "command_line",
            constraint: "valid_command_syntax",
        },
    }
}

fn parse_positive_u64(value: &str) -> Result<u64, String> {
    let number = value
        .parse::<u64>()
        .map_err(|_| "must be a positive integer".to_owned())?;
    if number == 0 {
        return Err("must be greater than zero".to_owned());
    }
    Ok(number)
}

fn parse_limit(value: &str) -> Result<usize, String> {
    let limit = value
        .parse::<usize>()
        .map_err(|_| "must be a positive integer".to_owned())?;

    if limit == 0 {
        return Err("must be greater than zero".to_owned());
    }

    Ok(limit)
}

fn parse_hunk_specs(value: &str) -> Result<Vec<HunkSpec>, ()> {
    let entries = split_hunk_entries(value)?;
    let mut hunks = Vec::with_capacity(entries.len());

    for entry in entries {
        let separator = last_unescaped_colon(entry)?;
        let path = decode_hunk_component(&entry[..separator])?;
        let range = decode_hunk_component(&entry[separator + 1..])?;
        if !valid_hunk_path(&path) {
            return Err(());
        }

        let lines = parse_hunk_range(&range)?;
        let spec = HunkSpec { path, lines };
        if hunks.contains(&spec) {
            return Err(());
        }
        hunks.push(spec);
    }

    Ok(hunks)
}

fn split_hunk_entries(value: &str) -> Result<Vec<&str>, ()> {
    if value.is_empty() {
        return Err(());
    }

    let mut entries = Vec::new();
    let mut entry_start = 0;
    let mut chars = value.char_indices();
    while let Some((index, character)) = chars.next() {
        match character {
            '\\' => match chars.next() {
                Some((_, '\\' | ',' | ':')) => {}
                _ => return Err(()),
            },
            ',' => {
                if index == entry_start {
                    return Err(());
                }
                entries.push(&value[entry_start..index]);
                entry_start = index + character.len_utf8();
            }
            _ => {}
        }
    }

    if entry_start == value.len() {
        return Err(());
    }
    entries.push(&value[entry_start..]);
    Ok(entries)
}

fn last_unescaped_colon(value: &str) -> Result<usize, ()> {
    let mut last = None;
    let mut chars = value.char_indices();
    while let Some((index, character)) = chars.next() {
        match character {
            '\\' => match chars.next() {
                Some((_, '\\' | ',' | ':')) => {}
                _ => return Err(()),
            },
            ':' => last = Some(index),
            _ => {}
        }
    }
    last.ok_or(())
}

fn decode_hunk_component(value: &str) -> Result<String, ()> {
    let mut decoded = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(character) = chars.next() {
        if character == '\\' {
            match chars.next() {
                Some(escaped) if matches!(escaped, '\\' | ',' | ':') => {
                    decoded.push(escaped);
                }
                _ => return Err(()),
            }
        } else {
            decoded.push(character);
        }
    }
    Ok(decoded)
}

pub(crate) fn parse_manifest_hunk(path: &str, lines: &str) -> Result<HunkSpec, ()> {
    if !valid_hunk_path(path) {
        return Err(());
    }
    Ok(HunkSpec {
        path: path.to_owned(),
        lines: parse_hunk_range(lines)?,
    })
}

fn valid_hunk_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|component| !component.is_empty() && component != "." && component != "..")
}

fn parse_hunk_range(value: &str) -> Result<HunkRange, ()> {
    if let Some((start, end)) = value.split_once('-') {
        if end.contains('-') {
            return Err(());
        }

        let start = parse_positive_u32(start)?;
        let end = parse_u32(end)?;
        if end == 0 {
            return Ok(HunkRange::Deletion { at: start });
        }
        if start > end {
            return Err(());
        }
        Ok(HunkRange::Lines { start, end })
    } else {
        let line = parse_positive_u32(value)?;
        Ok(HunkRange::Lines {
            start: line,
            end: line,
        })
    }
}

fn parse_positive_u32(value: &str) -> Result<u32, ()> {
    let value = parse_u32(value)?;
    if value == 0 {
        return Err(());
    }
    Ok(value)
}

fn parse_u32(value: &str) -> Result<u32, ()> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(());
    }
    value.parse::<u32>().map_err(|_| ())
}

fn parse_reorder_sequence(value: &str) -> Result<Vec<String>, ()> {
    let sequence = value
        .split(',')
        .map(|expression| {
            expression
                .trim_matches(|character: char| character.is_ascii_whitespace())
                .to_owned()
        })
        .collect::<Vec<_>>();

    if sequence.len() < 2 || sequence.iter().any(String::is_empty) {
        return Err(());
    }
    Ok(sequence)
}

#[cfg(test)]
mod tests {
    use super::{CommandInput, HunkRange, HunkSpec, ParsedCli, parse};

    fn parse_command(args: &[&str]) -> CommandInput {
        match parse(args.iter().copied()) {
            ParsedCli::Command(command) => command,
            other => panic!("expected command, got {other:?}"),
        }
    }

    #[test]
    fn parses_split_hunks_and_escaped_path_bytes() {
        assert_eq!(
            parse_command(&[
                "jj-axi",
                "split",
                "@",
                "--source-commit-id",
                "abcdef",
                "--hunks",
                r"dir/a\,b\:c.txt:2-4,deleted.txt:8-0",
                "--into",
                "description",
            ]),
            CommandInput::Split {
                change: "@".to_owned(),
                source_commit_id: "abcdef".to_owned(),
                hunks: vec![
                    HunkSpec {
                        path: "dir/a,b:c.txt".to_owned(),
                        lines: HunkRange::Lines { start: 2, end: 4 },
                    },
                    HunkSpec {
                        path: "deleted.txt".to_owned(),
                        lines: HunkRange::Deletion { at: 8 },
                    },
                ],
                into: "description".to_owned(),
            }
        );
    }

    #[test]
    fn parses_move_absorb_and_reorder() {
        assert_eq!(
            parse_command(&[
                "jj-axi",
                "move",
                "--from",
                "left",
                "--to",
                "right",
                "--source-commit-id",
                "abcdef",
                "--hunks",
                "file.txt:1",
            ]),
            CommandInput::Move {
                from: "left".to_owned(),
                to: "right".to_owned(),
                source_commit_id: "abcdef".to_owned(),
                hunks: vec![HunkSpec {
                    path: "file.txt".to_owned(),
                    lines: HunkRange::Lines { start: 1, end: 1 },
                }],
            }
        );
        assert_eq!(
            parse_command(&["jj-axi", "absorb", "--dry-run"]),
            CommandInput::Absorb { dry_run: true }
        );
        assert_eq!(
            parse_command(&["jj-axi", "reorder", "--sequence", "id1, id2"]),
            CommandInput::Reorder {
                sequence: vec!["id1".to_owned(), "id2".to_owned()],
            }
        );
    }

    #[test]
    fn malformed_m3_values_have_structured_detail() {
        assert_invalid(
            &[
                "jj-axi",
                "split",
                "@",
                "--source-commit-id",
                "abcdef",
                "--hunks",
                "file.txt:0",
                "--into",
                "x",
            ],
            "hunks",
            "post_image_hunk_spec",
        );
        assert_invalid(
            &["jj-axi", "reorder", "--sequence", "only"],
            "sequence",
            "at_least_two_revisions_oldest_to_newest",
        );
        assert_invalid(
            &["jj-axi", "split", "@", "--into", "x"],
            "command_line",
            "valid_command_syntax",
        );
    }

    fn assert_invalid(args: &[&str], expected_argument: &str, expected_constraint: &str) {
        match parse(args.iter().copied()) {
            ParsedCli::InvalidArgument {
                argument,
                constraint,
            } => {
                assert_eq!(argument, expected_argument);
                assert_eq!(constraint, expected_constraint);
            }
            other => panic!("expected invalid argument, got {other:?}"),
        }
    }

    #[test]
    fn rejects_invalid_hunk_paths_ranges_and_duplicates() {
        for hunks in [
            "",
            "file.txt",
            "/file.txt:1",
            "./file.txt:1",
            "dir//file.txt:1",
            "dir/../file.txt:1",
            "file.txt:0",
            "file.txt:2-1",
            "file.txt:1-2-3",
            "file.txt:1\\q",
            "file.txt:1\\",
            "file.txt:1,file.txt:1-1",
        ] {
            assert!(super::parse_hunk_specs(hunks).is_err(), "{hunks:?}");
        }
    }
}
