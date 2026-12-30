use super::files::{self, Change, read, safe_path};
use super::routes::route;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use walkdir::WalkDir;

const BEGIN: &[u8] = b"<!-- marshal:managed:start -->";
const END: &[u8] = b"<!-- marshal:managed:end -->";
const GEMINI: &str = ".gemini/commands/marshal.toml";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Block,
    File,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    created: bool,
    kind: Kind,
    owners: BTreeSet<String>,
    separator: String,
    sha256: String,
    /// The line ending that Marshal added after the block. Removal takes it away again.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    trailer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct State {
    pub agents: BTreeMap<String, String>,
    /// The reply mode of the report profile. Absent means concise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_mode: Option<String>,
    resources: BTreeMap<String, Record>,
    version: u8,
}

type Wanted = BTreeMap<String, (Kind, Vec<u8>)>;
pub(super) type Overlay = BTreeMap<String, Option<Vec<u8>>>;

pub(super) fn body(source: &Path) -> Result<String> {
    let text = fs::read_to_string(source.join("skills/marshal/SKILL.md"))?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut lines = text.split_inclusive('\n');
    ensure!(
        lines.next().is_some_and(|l| l.trim() == "---"),
        "Canonical skill is missing frontmatter"
    );
    ensure!(
        lines.any(|l| l.trim() == "---"),
        "Canonical skill has unterminated frontmatter"
    );
    Ok(lines
        .collect::<String>()
        .trim_start_matches('\n')
        .to_owned())
}

fn desired(agent: &str, scope: &str, mode: &str, source: &Path) -> Result<Wanted> {
    let mut wanted = BTreeMap::new();
    let Some(target) = route(agent, scope, mode) else {
        return Ok(wanted);
    };
    if mode == "report" {
        let skill = fs::read_to_string(source.join("SKILL.md"))?;
        if agent == "agy" {
            for (file, bytes) in super::setup::package(&skill) {
                wanted.insert(file, (Kind::File, bytes));
            }
        } else {
            wanted.insert(
                target.into(),
                (
                    Kind::Block,
                    super::setup::instructions(&skill)?.as_bytes().to_vec(),
                ),
            );
            let directory = target.rsplit_once('/').unwrap().0;
            wanted.insert(
                format!("{directory}/skills/marshal-report/SKILL.md"),
                (Kind::File, skill.into_bytes()),
            );
        }
    } else if mode == "always-on" {
        let text = body(source)?;
        let item = if target.ends_with(".mdc") {
            (
                Kind::File,
                format!("---\nalwaysApply: true\n---\n\n{text}").into_bytes(),
            )
        } else {
            (Kind::Block, text.into_bytes())
        };
        wanted.insert(target.into(), item);
    } else if target == "command" {
        let prompt = serde_json::to_string(&(body(source)? + "\n{{args}}\n"))?;
        wanted.insert(
            GEMINI.into(),
            (
                Kind::File,
                format!("description = \"ADHD-friendly output\"\nprompt = {prompt}\n").into_bytes(),
            ),
        );
    } else {
        let tree = source.join("skills/marshal");
        for entry in WalkDir::new(&tree).min_depth(1).sort_by_file_name() {
            let file = entry?;
            ensure!(
                !file.file_type().is_symlink(),
                "Symlink in canonical skill: {}",
                file.path().display()
            );
            if file.file_type().is_file() {
                let relative = file
                    .path()
                    .strip_prefix(&tree)?
                    .to_string_lossy()
                    .replace('\\', "/");
                wanted.insert(
                    format!("{target}/marshal/{relative}"),
                    (Kind::File, fs::read(file.path())?),
                );
            }
        }
    }
    Ok(wanted)
}

fn contains(data: &[u8], needle: &[u8]) -> bool {
    data.windows(needle.len()).any(|w| w == needle)
}

/// Recognize the instructions themselves. A word such as "Unmarshal" is not an installation.
fn mentions_skill(data: &[u8]) -> bool {
    contains(data, b"The reader has ADHD")
        || data.split(|byte| *byte == b'\n').any(|line| {
            matches!(
                line.trim_ascii(),
                b"# marshal"
                    | b"## User-facing reports"
                    | b"name: marshal"
                    | b"name: marshal-report"
            )
        })
}

fn block(data: &[u8]) -> Result<std::ops::Range<usize>> {
    let find = |marker: &[u8]| -> Result<usize> {
        let mut indices = data
            .windows(marker.len())
            .enumerate()
            .filter(|(_, slice)| *slice == marker);
        match (indices.next(), indices.next()) {
            (Some((start, _)), None) => Ok(start),
            _ => bail!("Managed markers missing, duplicated or malformed"),
        }
    };
    let start = find(BEGIN)?;
    let end = find(END)? + END.len();
    ensure!(end > start, "Managed markers out of order");
    Ok(start..end)
}

fn digest(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Record {
    fn verify<'a>(&self, data: Option<&'a [u8]>) -> Result<&'a [u8]> {
        let data = data
            .context("Managed content is missing; restore it before changing the installation")?;
        let owned = if self.kind == Kind::Block {
            &data[block(data)?]
        } else {
            data
        };
        ensure!(
            digest(owned) == self.sha256,
            "Managed content was edited; preserve/reconcile your edits before retrying"
        );
        Ok(data)
    }
    fn remove(&self, data: &[u8]) -> Result<Option<Vec<u8>>> {
        if self.kind == Kind::File {
            return Ok(None);
        }
        let mut region = block(data)?;
        if data[..region.start].ends_with(self.separator.as_bytes()) {
            region.start -= self.separator.len();
        }
        if !self.trailer.is_empty() && data[region.end..].starts_with(self.trailer.as_bytes()) {
            region.end += self.trailer.len();
        }
        let remaining = [&data[..region.start], &data[region.end..]].concat();
        Ok((!self.created || !remaining.is_empty()).then_some(remaining))
    }
}

fn render(
    data: Option<&[u8]>,
    record: Option<&Record>,
    kind: Kind,
    content: &[u8],
) -> Result<(Vec<u8>, String, String, String)> {
    if kind == Kind::File {
        return Ok((
            content.to_vec(),
            digest(content),
            String::new(),
            String::new(),
        ));
    }
    let existing = data.unwrap_or(b"");
    let eol = if contains(existing, b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let normalized = std::str::from_utf8(content)?
        .replace("\r\n", "\n")
        .replace('\n', eol);
    let rendered = [BEGIN, eol.as_bytes(), normalized.as_bytes(), END].concat();
    let hash = digest(&rendered);
    if let Some(record) = record {
        let bounds = block(existing)?;
        return Ok((
            [
                &existing[..bounds.start],
                &rendered,
                &existing[bounds.end..],
            ]
            .concat(),
            hash,
            record.separator.clone(),
            record.trailer.clone(),
        ));
    }
    ensure!(
        !contains(existing, BEGIN) && !contains(existing, END) && !mentions_skill(existing),
        "Existing unmanaged skill/rules detected; use the existing INSTALL.md procedure"
    );
    let separator = if existing.is_empty() {
        String::new()
    } else {
        eol.repeat(2)
    };
    // Text that a user appends later must start on its own line, not join the end marker.
    Ok((
        [existing, separator.as_bytes(), &rendered, eol.as_bytes()].concat(),
        hash,
        separator,
        eol.to_owned(),
    ))
}

impl State {
    pub fn load(root: &Path, scope: &str) -> Result<Self> {
        let Some(bytes) = read(&safe_path(root, files::MANIFEST)?)? else {
            return Ok(Self {
                agents: BTreeMap::new(),
                reply_mode: None,
                resources: BTreeMap::new(),
                version: 1,
            });
        };
        let value: serde_json::Value = serde_json::from_slice(&bytes)?;
        ensure!(value["version"] == 1, "Unsupported installation manifest");
        let agents = value["agents"]
            .as_object()
            .context("Invalid installation manifest")?;
        let resources = value["resources"]
            .as_object()
            .context("Invalid installation manifest")?;
        ensure!(
            matches!(
                value.get("reply_mode").map(|mode| mode.as_str()),
                None | Some(Some("concise" | "verbose"))
            ),
            "Invalid reply mode in manifest"
        );
        for (agent, mode) in agents {
            ensure!(
                mode.as_str()
                    .is_some_and(|m| route(agent, scope, m).is_some()),
                "Invalid agent/mode in manifest"
            );
        }
        // The destinations of the AGY package, listed once for every resource below.
        let package: BTreeSet<String> = super::setup::package("")
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        for (rel, record) in resources {
            safe_path(root, rel)?;
            ensure!(
                matches!(record["kind"].as_str(), Some("file" | "block")),
                "Invalid resource in manifest"
            );
            let owners = record["owners"]
                .as_array()
                .filter(|x| !x.is_empty())
                .context("Invalid resource owners")?;
            ensure!(
                record["sha256"].as_str().is_some_and(|s| s.len() == 64),
                "Invalid resource hash"
            );
            ensure!(
                record["created"].is_boolean()
                    && matches!(record["separator"].as_str(), Some("" | "\n\n" | "\r\n\r\n"))
                    && (record.get("trailer").is_none()
                        || matches!(record["trailer"].as_str(), Some("" | "\n" | "\r\n"))),
                "Invalid resource metadata"
            );
            for agent in owners {
                let agent = agent.as_str().context("Unknown resource owner")?;
                let mode = agents
                    .get(agent)
                    .and_then(|m| m.as_str())
                    .context("Unknown resource owner")?;
                let target = route(agent, scope, mode).context("Invalid agent/mode in manifest")?;
                let allowed = match (mode, target) {
                    ("report", _) if agent == "agy" => {
                        package.contains(rel) && record["kind"] == "file"
                    }
                    ("report", _) => {
                        (rel == target && record["kind"] == "block")
                            || (rel
                                == &format!(
                                    "{}/skills/marshal-report/SKILL.md",
                                    target.rsplit_once('/').unwrap().0
                                )
                                && record["kind"] == "file")
                    }
                    ("always-on", _) => rel == target,
                    (_, "command") => rel == GEMINI,
                    _ => rel.starts_with(&format!("{target}/marshal/")),
                };
                ensure!(
                    allowed,
                    "Manifest destination does not belong to its adapter: {rel}"
                );
            }
        }
        Ok(serde_json::from_value(value)?)
    }

    pub fn status(&self, root: &Path, scope: &str, source: &Path, agent: &str) -> Result<String> {
        if let Some(mode) = self.agents.get(agent) {
            let check = || -> Result<()> {
                let mut owned = self
                    .resources
                    .iter()
                    .filter(|(_, r)| r.owners.contains(agent))
                    .peekable();
                ensure!(owned.peek().is_some(), "Manifest has no managed resources");
                for (rel, record) in owned {
                    record.verify(read(&safe_path(root, rel)?)?.as_deref())?;
                }
                Ok(())
            };
            return Ok(match check() {
                Ok(()) => format!("managed {mode}, hashes match; runtime behavior not verified"),
                Err(error) => format!("managed {mode}, drift: {error}"),
            });
        }
        for mode in ["on-demand", "always-on"] {
            for (rel, (kind, _)) in desired(agent, scope, mode, source)? {
                if let Some(data) = read(&safe_path(root, &rel)?)?
                    && (kind == Kind::File || mentions_skill(&data))
                {
                    return Ok("unmanaged/shared installation detected; review INSTALL.md before changing it".into());
                }
            }
        }
        Ok(
            "not managed; native/UI installations not inspected; consult INSTALL.md or export"
                .into(),
        )
    }

    pub fn with_manifest(&self, root: &Path, changes: &mut Vec<Change>) -> Result<()> {
        let mut value = serde_json::to_value(self)?;
        value.sort_all_objects();
        let mut bytes = serde_json::to_vec_pretty(&value)?;
        bytes.push(b'\n');
        let empty = self.agents.is_empty() && self.resources.is_empty();
        changes.push(Change {
            path: files::MANIFEST.into(),
            before: read(&safe_path(root, files::MANIFEST)?)?,
            after: (!empty).then_some(bytes),
        });
        Ok(())
    }
}

pub(super) struct Plan<'a> {
    pub root: &'a Path,
    pub source: &'a Path,
    pub scope: &'a str,
    pub action: &'a str,
    pub selected: &'a [String],
    pub overlay: &'a Overlay,
}

impl Plan<'_> {
    pub fn prepare(&self, state: &State, agent: &str, mode: &str) -> Result<(State, Vec<Change>)> {
        ensure!(
            self.action == "install" || state.agents.contains_key(agent),
            "Not managed here; use INSTALL.md for an existing native/manual installation"
        );
        let mut next = state.clone();
        let mut changes = Vec::new();
        let mut wanted = BTreeMap::new();
        if self.action != "uninstall" {
            wanted = desired(agent, self.scope, mode, self.source)?;
            if mode == "on-demand"
                && let Some(target) = route(agent, self.scope, mode)
                && target != "command"
            {
                let prefix = format!("{target}/marshal");
                let directory = safe_path(self.root, &prefix)?;
                let managed = state
                    .resources
                    .keys()
                    .any(|rel| rel.starts_with(&format!("{prefix}/")));
                if !managed && directory.exists() {
                    for entry in WalkDir::new(&directory).min_depth(1) {
                        let kind = entry?.file_type();
                        ensure!(
                            !kind.is_symlink() && !kind.is_file(),
                            "Unmanaged skill directory exists: {}",
                            directory.display()
                        );
                    }
                }
            }
            next.agents.insert(agent.into(), mode.into());
        } else {
            next.agents.remove(agent);
        }
        let mut paths: BTreeSet<_> = wanted.keys().collect();
        paths.extend(
            state
                .resources
                .iter()
                .filter_map(|(path, r)| r.owners.contains(agent).then_some(path)),
        );
        for rel in paths {
            let path = safe_path(self.root, rel)?;
            let before = match self.overlay.get(rel) {
                Some(data) => data.clone(),
                None => read(&path)?,
            };
            let record = state.resources.get(rel);
            // The user deleted the file that turns AGY's rules on. That is their off switch:
            // leave it off, and keep the record so that a later run does not turn it on.
            if before.is_none() && record.is_some() && rel == super::setup::FLAG {
                if !wanted.contains_key(rel)
                    && let Some(resource) = next.resources.get_mut(rel)
                {
                    resource.owners.remove(agent);
                    if resource.owners.is_empty() {
                        next.resources.remove(rel);
                    }
                }
                continue;
            }
            if let Some(rec) = record {
                rec.verify(before.as_deref())?;
            } else if before.is_some() && wanted[rel].0 == Kind::File {
                bail!("Unmanaged file exists: {}", path.display());
            }
            let after = if let Some((kind, content)) = wanted.get(rel) {
                ensure!(
                    record.is_none_or(|r| r.kind == *kind),
                    "Conflicting adapter resource kinds"
                );
                let (updated, sha256, separator, trailer) =
                    render(before.as_deref(), record, *kind, content)?;
                let mut owners = record.map(|r| r.owners.clone()).unwrap_or_default();
                if let Some(rec) = record {
                    ensure!(
                        sha256 == rec.sha256
                            || owners.iter().all(|owner| self.selected.contains(owner)),
                        "Shared content changed; select all owners to update: {rel}"
                    );
                }
                owners.insert(agent.to_owned());
                next.resources.insert(
                    rel.clone(),
                    Record {
                        kind: *kind,
                        owners,
                        sha256,
                        separator,
                        trailer,
                        created: record.map_or(before.is_none(), |r| r.created),
                    },
                );
                Some(updated)
            } else {
                let resource = next
                    .resources
                    .get_mut(rel)
                    .context("Unknown resource owner")?;
                resource.owners.remove(agent);
                if resource.owners.is_empty() {
                    let updated = resource
                        .remove(before.as_deref().context("Managed content is missing")?)?;
                    next.resources.remove(rel);
                    updated
                } else {
                    continue;
                }
            };
            if before != after {
                changes.push(Change {
                    path: rel.clone(),
                    before,
                    after,
                });
            }
        }
        Ok((next, changes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn copy_source() -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        let source = crate::root().join("skills/marshal");
        for entry in WalkDir::new(&source) {
            let entry = entry.unwrap();
            let path = dir
                .path()
                .join("skills/marshal")
                .join(entry.path().strip_prefix(&source).unwrap());
            if entry.file_type().is_dir() {
                fs::create_dir_all(path).unwrap();
            } else {
                fs::copy(entry.path(), path).unwrap();
            }
        }
        dir
    }

    #[test]
    fn update_from_checkout_and_shared_owners() {
        let project = tempdir().unwrap();
        let source = copy_source();
        let root = project.path();
        let mut state = State::load(root, "project").unwrap();
        let selected = ["codex".to_owned(), "opencode".to_owned()];
        let mut plan = Plan {
            root,
            source: source.path(),
            scope: "project",
            action: "install",
            selected: &selected,
            overlay: &Overlay::new(),
        };
        for agent in &selected {
            let (next, changes) = plan.prepare(&state, agent, "on-demand").unwrap();
            files::commit(root, &changes).unwrap();
            state = next;
        }
        let target = source.path().join("skills/marshal/SKILL.md");
        fs::write(target, b"Updated source").unwrap();
        plan.action = "update";
        plan.selected = &selected[..1];
        assert!(
            plan.prepare(&state, "codex", "on-demand")
                .unwrap_err()
                .to_string()
                .contains("select all owners")
        );
        plan.selected = &selected;
        for agent in &selected {
            let (next, changes) = plan.prepare(&state, agent, "on-demand").unwrap();
            files::commit(root, &changes).unwrap();
            state = next;
        }
        assert_eq!(
            fs::read(root.join(".agents/skills/marshal/SKILL.md")).unwrap(),
            b"Updated source"
        );
    }

    #[test]
    fn update_removes_only_old_owned_source_files() {
        let project = tempdir().unwrap();
        let source = copy_source();
        let root = project.path();
        let state = State::load(root, "project").unwrap();
        let mut plan = Plan {
            root,
            source: source.path(),
            scope: "project",
            action: "install",
            selected: &["codex".to_owned()],
            overlay: &Overlay::new(),
        };
        let (state, changes) = plan.prepare(&state, "codex", "on-demand").unwrap();
        files::commit(root, &changes).unwrap();
        let directory = root.join(".agents/skills/marshal");
        fs::write(directory.join("personal.txt"), "keep").unwrap();
        fs::remove_file(source.path().join("skills/marshal/agents/gemini.toml")).unwrap();
        plan.action = "update";
        let (_, changes) = plan.prepare(&state, "codex", "on-demand").unwrap();
        files::commit(root, &changes).unwrap();
        assert!(!directory.join("agents/gemini.toml").exists());
        assert_eq!(fs::read(directory.join("personal.txt")).unwrap(), b"keep");
    }
}
