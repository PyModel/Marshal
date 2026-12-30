use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const SKILL: &str = ".agents/skills/marshal/SKILL.md";
const STATE: &str = ".marshal-install/manifest.json";

fn invoke(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_marshal"))
        .arg("manage-install")
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .output()
        .expect("run isolated installer")
}

fn project(home: &Path, args: &[&str], code: i32) -> String {
    let out = invoke(
        home,
        &[args, &["--project", home.to_str().unwrap()]].concat(),
    );
    assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
    if code == 1 {
        String::from_utf8(out.stderr).unwrap()
    } else {
        String::from_utf8(out.stdout).unwrap()
    }
}

#[test]
fn export_is_exact_body() {
    let dir = tempfile::tempdir().unwrap();
    let skill = include_str!("../../plugins/marshal/skills/marshal/SKILL.md");
    let body = skill
        .split_once("\n---\n")
        .unwrap()
        .1
        .trim_start_matches('\n');
    assert_eq!(invoke(dir.path(), &["export"]).stdout, body.as_bytes());
}

#[test]
fn all_automatic_routes_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let out = invoke(dir.path(), &["list"]);
    let matrix = String::from_utf8(out.stdout).unwrap();
    assert_eq!(matrix.lines().count(), 18);
    for row in matrix.lines().skip(1).take(16) {
        let mut columns = row.split(" | ");
        let agent = columns.next().unwrap();
        for (scope, routes) in columns.enumerate() {
            for (mode, capability) in ["on-demand", "always-on"]
                .into_iter()
                .zip(routes.split(" / "))
            {
                let temp = tempfile::tempdir().unwrap();
                let home = temp.path().canonicalize().unwrap();
                let mut args = vec!["install", "--agent", agent, "--mode", mode, "--apply"];
                if scope == 0 {
                    args.extend(["--project", home.to_str().unwrap()]);
                } else {
                    args.push("--user");
                }
                let out = invoke(&home, &args);
                if capability != "automatic" {
                    assert_eq!(out.status.code(), Some(2), "{args:?} {out:?}");
                    assert!(String::from_utf8(out.stdout).unwrap().contains(capability));
                    assert_eq!(home.read_dir().unwrap().count(), 0);
                    continue;
                }
                assert!(out.status.success(), "{args:?}: {out:?}");
                args.drain(3..6);
                args[0] = "status";
                let out = invoke(&home, &args);
                assert!(
                    String::from_utf8(out.stdout)
                        .unwrap()
                        .contains("hashes match"),
                    "{args:?}"
                );
                args[0] = "uninstall";
                args.push("--apply");
                assert!(invoke(&home, &args).status.success());
                assert!(!home.join(STATE).try_exists().unwrap(), "{args:?}");
                assert!(
                    !home.join(".marshal-install").try_exists().unwrap(),
                    "{args:?}"
                );
            }
        }
    }
}

#[test]
fn preview_never_writes_and_deduplicates_shared_paths() {
    let dir = tempfile::tempdir().unwrap();
    let out = project(
        dir.path(),
        &["install", "--agent", "codex", "--agent", "opencode"],
        0,
    );
    assert_eq!(out.matches("create: ").count(), 3);
    assert!(out.contains("opencode: install on-demand; 0 file change(s)"));
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[test]
fn repeated_install_and_reinstall_after_uninstall() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let install = ["install", "--agent", "codex", "--apply"];
    project(path, &install, 0);
    assert!(project(path, &install, 0).contains("0 file change(s)"));
    project(path, &["uninstall", "--agent", "codex", "--apply"], 0);
    assert!(!path.join(SKILL).exists());
    project(path, &install, 0);
    assert!(path.join(SKILL).is_file());
}

#[test]
fn block_preserves_crlf_and_external_edits() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let target = path.join("AGENTS.md");
    fs::write(&target, b"hello\r\n").unwrap();
    project(
        path,
        &[
            "install",
            "--agent",
            "codex",
            "--mode",
            "always-on",
            "--apply",
        ],
        0,
    );
    let mut data = fs::read(&target).unwrap();
    assert!(data.starts_with(b"hello\r\n\r\n\r\n<!-- marshal:managed:start -->\r\n"));
    data.extend_from_slice(b"\r\nlater");
    fs::write(&target, data).unwrap();
    project(path, &["update", "--agent", "codex", "--apply"], 0);
    project(path, &["uninstall", "--agent", "codex", "--apply"], 0);
    assert_eq!(fs::read(&target).unwrap(), b"hello\r\n\r\nlater");
}

#[test]
fn empty_existing_file_remains_after_uninstall() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("AGENTS.md");
    fs::write(&target, b"").unwrap();
    project(
        dir.path(),
        &[
            "install",
            "--agent",
            "codex",
            "--mode",
            "always-on",
            "--apply",
        ],
        0,
    );
    project(dir.path(), &["uninstall", "--agent", "codex", "--apply"], 0);
    assert!(fs::read(target).unwrap().is_empty());
}

#[test]
fn mode_transition_removes_previous_resources() {
    let dir = tempfile::tempdir().unwrap();
    for mode in ["on-demand", "always-on", "on-demand"] {
        project(
            dir.path(),
            &["install", "--agent", "codex", "--mode", mode, "--apply"],
            0,
        );
        assert_eq!(dir.path().join(SKILL).exists(), mode == "on-demand");
        assert_eq!(dir.path().join("AGENTS.md").exists(), mode == "always-on");
    }
}

#[test]
fn edit_blocks_update_remove_and_transition() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path(), &["install", "--agent", "codex", "--apply"], 0);
    let target = dir.path().join(SKILL);
    fs::write(&target, b"my edits").unwrap();
    for action in ["update", "uninstall", "install"] {
        let mut args = vec![action, "--agent", "codex", "--apply"];
        if action == "install" {
            args.extend(["--mode", "always-on"]);
        }
        assert!(project(dir.path(), &args, 1).contains("edited"));
        assert_eq!(fs::read(&target).unwrap(), b"my edits");
    }
}

#[test]
fn block_edit_and_missing_markers_rejected() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        &[
            "install",
            "--agent",
            "codex",
            "--mode",
            "always-on",
            "--apply",
        ],
        0,
    );
    let target = dir.path().join("AGENTS.md");
    let original = fs::read_to_string(&target).unwrap();
    let end = "<!-- marshal:managed:end -->";
    for edit in [
        original.replace("# marshal", "# changed"),
        original.replace(end, ""),
        format!("{original}{end}"),
    ] {
        fs::write(&target, &edit).unwrap();
        project(dir.path(), &["uninstall", "--agent", "codex", "--apply"], 1);
        assert_eq!(fs::read_to_string(&target).unwrap(), edit);
    }
}

#[test]
fn unmanaged_files_and_skill_directories_are_not_adopted() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join(".agents/skills/marshal");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("notes.txt"), b"keep").unwrap();
    assert!(
        project(dir.path(), &["install", "--agent", "codex", "--apply"], 1).contains("Unmanaged")
    );
    assert!(!dir.path().join(SKILL).exists());
}

#[test]
fn unmanaged_rules_are_not_duplicated() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("AGENTS.md"), "# marshal\nmanual rules").unwrap();
    assert!(
        project(
            dir.path(),
            &[
                "install",
                "--agent",
                "codex",
                "--mode",
                "always-on",
                "--apply"
            ],
            1
        )
        .contains("unmanaged")
    );
}

#[test]
fn shared_files_reference_counted() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        &[
            "install", "--agent", "codex", "--agent", "opencode", "--apply",
        ],
        0,
    );
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path().join(STATE)).unwrap()).unwrap();
    assert_eq!(
        state["resources"][SKILL]["owners"],
        serde_json::json!(["codex", "opencode"])
    );
    for agent in ["codex", "opencode"] {
        project(dir.path(), &["uninstall", "--agent", agent, "--apply"], 0);
        assert_eq!(dir.path().join(SKILL).exists(), agent == "codex");
    }
}

#[test]
fn shared_block_survives_removing_one_owner() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        &[
            "install",
            "--agent",
            "codex",
            "--agent",
            "hermes",
            "--mode",
            "always-on",
            "--apply",
        ],
        0,
    );
    for agent in ["codex", "hermes"] {
        project(dir.path(), &["uninstall", "--agent", agent, "--apply"], 0);
        assert_eq!(dir.path().join("AGENTS.md").exists(), agent == "codex");
    }
}

#[test]
fn partial_agent_failure_keeps_successful_agent() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join(".cursor/skills/marshal");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("SKILL.md"), "mine").unwrap();
    assert!(
        project(
            dir.path(),
            &[
                "install", "--agent", "codex", "--agent", "cursor", "--apply"
            ],
            1
        )
        .contains("Unmanaged")
    );
    assert!(dir.path().join(SKILL).exists());
}

#[cfg(unix)]
#[test]
fn symlink_destination_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(dir.path(), dir.path().join(".agents")).unwrap();
    assert!(project(dir.path(), &["install", "--agent", "codex", "--apply"], 1).contains("Linked"));
}

#[test]
fn hardlink_destination_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("original"), "mine").unwrap();
    fs::hard_link(dir.path().join("original"), dir.path().join("AGENTS.md")).unwrap();
    assert!(
        project(
            dir.path(),
            &[
                "install",
                "--agent",
                "codex",
                "--mode",
                "always-on",
                "--apply"
            ],
            1
        )
        .contains("Hard-linked")
    );
}

#[test]
fn manifest_cannot_redirect_writes() {
    let dir = tempfile::tempdir().unwrap();
    project(
        dir.path(),
        &[
            "install",
            "--agent",
            "codex",
            "--mode",
            "always-on",
            "--apply",
        ],
        0,
    );
    let path = dir.path().join(STATE);
    let content = fs::read_to_string(&path)
        .unwrap()
        .replace("AGENTS.md", "private.txt");
    fs::write(&path, content).unwrap();
    assert!(
        project(dir.path(), &["uninstall", "--agent", "codex", "--apply"], 1)
            .contains("does not belong")
    );
}

#[test]
fn missing_managed_file_reported_as_drift() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path(), &["install", "--agent", "codex", "--apply"], 0);
    fs::remove_file(dir.path().join(SKILL)).unwrap();
    let out = invoke(
        dir.path(),
        &[
            "status",
            "--agent",
            "codex",
            "--project",
            dir.path().to_str().unwrap(),
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8(out.stdout).unwrap().contains("drift"));
}

#[test]
fn status_does_not_claim_native_install_absent() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        project(dir.path(), &["status", "--agent", "pi"], 0)
            .contains("native/UI installations not inspected")
    );
}

#[test]
fn guided_and_unsupported_no_commands_or_writes() {
    let dir = tempfile::tempdir().unwrap();
    let result = project(
        dir.path(),
        &[
            "install",
            "--agent",
            "qwen",
            "--mode",
            "always-on",
            "--apply",
        ],
        2,
    );
    assert!(result.contains("unsupported"));
    assert!(!result.contains("Native alternative"));
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[test]
fn custom_configuration_is_guided_without_writes() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_marshal"))
        .args([
            "manage-install",
            "install",
            "--agent",
            "codex",
            "--user",
            "--apply",
        ])
        .env_clear()
        .env("HOME", dir.path())
        .env("CODEX_HOME", "custom")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("custom configuration")
    );
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[test]
fn guided_native_dependency_is_not_installed() {
    let dir = tempfile::tempdir().unwrap();
    let out = invoke(
        dir.path(),
        &["install", "--agent", "qwen", "--user", "--apply"],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("Dependency missing: qwen")
    );
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[test]
fn existing_documented_snippet_is_detected() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("AGENTS.md"), "The reader has ADHD").unwrap();
    assert!(
        project(
            dir.path(),
            &["install", "--agent", "codex", "--mode", "always-on"],
            1
        )
        .contains("unmanaged")
    );
    assert!(project(dir.path(), &["status", "--agent", "codex"], 0).contains("unmanaged"));
}

#[test]
fn lock_blocks_competing_run_without_removing_it() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join(".marshal-install/lock");
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    fs::write(&lock, b"other run").unwrap();
    let holder = fs::File::open(&lock).unwrap();
    holder.try_lock().unwrap();
    project(dir.path(), &["install", "--agent", "codex", "--apply"], 1);
    assert_eq!(fs::read(lock).unwrap(), b"other run");
}

#[test]
fn scope_required() {
    let dir = tempfile::tempdir().unwrap();
    let out = invoke(dir.path(), &["install", "--agent", "codex"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("one of the arguments --project --user is required")
    );
}

#[test]
fn user_scope_isolated() {
    let dir = tempfile::tempdir().unwrap();
    let out = invoke(
        dir.path(),
        &[
            "install",
            "--agent",
            "codex",
            "--user",
            "--mode",
            "always-on",
            "--apply",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert!(dir.path().join(".codex/AGENTS.md").exists());
    assert!(!dir.path().join("AGENTS.md").exists());
}

#[test]
fn gemini_prompt_uses_canonical_body() {
    let dir = tempfile::tempdir().unwrap();
    let out = invoke(
        dir.path(),
        &["install", "--agent", "gemini", "--user", "--apply"],
    );
    assert!(out.status.success(), "{out:?}");
    let file = fs::read_to_string(dir.path().join(".gemini/commands/marshal.toml")).unwrap();
    let prompt: String = serde_json::from_str(file.split_once("prompt = ").unwrap().1).unwrap();
    let mut body = invoke(dir.path(), &["export"]).stdout;
    body.extend_from_slice(b"\n{{args}}\n");
    assert_eq!(prompt.as_bytes(), body);
}

#[test]
fn unicode_directory_subprocess() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("ação");
    fs::create_dir(&path).unwrap();
    project(&path, &["install", "--agent", "codex", "--apply"], 0);
    assert!(path.join(SKILL).is_file());
}

#[test]
fn explicit_boolean_values_are_rejected_before_writes() {
    for (flag, other) in [
        ("--apply=false", "--user"),
        ("--user=false", "--apply"),
        ("--apply=", "--user"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let out = invoke(dir.path(), &["install", "--agent", "codex", flag, other]);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0, "{flag}");
        assert_eq!(out.status.code(), Some(2));
        let (name, value) = flag.split_once('=').unwrap();
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(
            error.ends_with(&format!(
                "argument {name}: ignored explicit argument '{value}'\n"
            )),
            "{error}"
        );
    }
}

const ALWAYS: &[&str] = &[
    "install",
    "--agent",
    "codex",
    "--mode",
    "always-on",
    "--apply",
];

#[test]
fn abandoned_lock_file_does_not_block() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".marshal-install")).unwrap();
    fs::write(dir.path().join(".marshal-install/lock"), b"").unwrap();
    project(dir.path(), ALWAYS, 0);
    project(dir.path(), &["status", "--agent", "codex"], 0);
    assert!(!dir.path().join(".marshal-install/lock").exists());
}

#[test]
fn unrelated_words_are_not_an_existing_installation() {
    let dir = tempfile::tempdir().unwrap();
    let rules = "Use json.Unmarshal for decoding.\nThe marshal of the parade is absent.\n";
    fs::write(dir.path().join("AGENTS.md"), rules).unwrap();
    project(dir.path(), ALWAYS, 0);
    let text = fs::read_to_string(dir.path().join("AGENTS.md")).unwrap();
    assert!(text.starts_with(rules));
    // Text that a user appends later starts on its own line.
    assert!(text.ends_with("-->\n"), "{text:?}");
    project(dir.path(), &["uninstall", "--agent", "codex", "--apply"], 0);
    assert_eq!(
        fs::read_to_string(dir.path().join("AGENTS.md")).unwrap(),
        rules
    );
}

#[test]
fn a_copy_of_the_instructions_is_an_existing_installation() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("AGENTS.md"),
        "## User-facing reports\n\nLead with the result.\n",
    )
    .unwrap();
    assert!(project(dir.path(), ALWAYS, 1).contains("unmanaged"));
}

#[test]
fn uninstall_leaves_no_installer_state() {
    let dir = tempfile::tempdir().unwrap();
    project(dir.path(), &["install", "--agent", "codex", "--apply"], 0);
    project(dir.path(), &["uninstall", "--agent", "codex", "--apply"], 0);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn new_instruction_files_are_readable_by_other_accounts() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    project(dir.path(), ALWAYS, 0);
    let mode = |path: &str| {
        fs::metadata(dir.path().join(path))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode("AGENTS.md"), 0o644);
    assert_eq!(mode(STATE), 0o600);
}

#[test]
fn interrupted_run_is_rolled_back_by_the_next_run() {
    let dir = tempfile::tempdir().unwrap();
    // The first of two writes happened; the manifest write did not.
    fs::write(dir.path().join("AGENTS.md"), "half-applied\n").unwrap();
    fs::create_dir_all(dir.path().join(".marshal-install")).unwrap();
    let journal = dir.path().join(".marshal-install/journal.json");
    fs::write(
        &journal,
        r#"[{"path":"AGENTS.md","before":"mine\n","after":"half-applied\n"},
            {"path":".marshal-install/manifest.json","before":null,"after":"{}"}]"#,
    )
    .unwrap();
    // A preview does not change files, so it refuses to describe a half-applied state.
    let preview = project(
        dir.path(),
        &["install", "--agent", "codex", "--mode", "always-on"],
        1,
    );
    assert!(preview.contains("interrupted run"), "{preview}");
    assert_eq!(
        fs::read_to_string(dir.path().join("AGENTS.md")).unwrap(),
        "half-applied\n"
    );

    project(dir.path(), ALWAYS, 0);
    assert!(!journal.exists());
    let text = fs::read_to_string(dir.path().join("AGENTS.md")).unwrap();
    assert!(text.starts_with("mine\n") && text.contains("marshal:managed:start"));
    assert!(!text.contains("half-applied"));
}

#[test]
fn interrupted_run_with_later_edits_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("AGENTS.md"), "edited after the crash\n").unwrap();
    fs::create_dir_all(dir.path().join(".marshal-install")).unwrap();
    fs::write(
        dir.path().join(".marshal-install/journal.json"),
        r#"[{"path":"AGENTS.md","before":"mine\n","after":"half-applied\n"}]"#,
    )
    .unwrap();
    assert!(project(dir.path(), ALWAYS, 1).contains("unexpected state"));
    assert_eq!(
        fs::read_to_string(dir.path().join("AGENTS.md")).unwrap(),
        "edited after the crash\n"
    );
}

#[test]
fn a_reader_that_closes_the_pipe_is_not_a_crash() {
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_marshal"))
        .args(["manage-install", "list"])
        .env_clear()
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
}

#[test]
fn status_covers_the_agy_plugin_of_setup() {
    let dir = tempfile::tempdir().unwrap();
    let out = invoke(dir.path(), &["status", "--agent", "agy", "--user"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("agy: not managed")
    );
}
