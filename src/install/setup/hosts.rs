//! Which coding agents setup installs for, and the prompt that lets the user pick them.
use anyhow::{Result, ensure};
use std::{
    io::{self, BufRead, Write},
    path::Path,
};

/// Every supported host: its id, its name, and the directory that shows it is in use.
pub(super) const HOSTS: [(&str, &str, &str); 6] = [
    ("agy", "AGY", ".gemini"),
    ("codex", "Codex", ".codex"),
    ("claude", "Claude Code", ".claude"),
    ("pi", "Pi", ".pi"),
    ("omp", "OMP", ".omp"),
    ("opencode", "OpenCode", ".config/opencode"),
];

pub(super) fn ids() -> [&'static str; 6] {
    HOSTS.map(|(id, _, _)| id)
}

/// The hosts that have a configuration directory in this home.
fn found(home: &Path) -> Vec<bool> {
    HOSTS
        .iter()
        .map(|(_, _, dir)| home.join(dir).is_dir())
        .collect()
}

/// Read one answer and change the selection. `None` means the input is closed.
fn toggle(answer: &str, picked: &mut [bool]) -> Result<bool, String> {
    let words: Vec<&str> = answer
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() {
        return Ok(true);
    }
    let mut next = picked.to_vec();
    for word in words {
        match word.to_ascii_lowercase().as_str() {
            "a" | "all" => next.fill(true),
            "n" | "none" => next.fill(false),
            other => {
                let index = other
                    .parse::<usize>()
                    .ok()
                    .filter(|number| (1..=next.len()).contains(number))
                    .or_else(|| {
                        HOSTS
                            .iter()
                            .position(|(id, _, _)| *id == other)
                            .map(|i| i + 1)
                    })
                    .ok_or_else(|| format!("Unknown choice: {word}"))?;
                next[index - 1] = !next[index - 1];
            }
        }
    }
    picked.copy_from_slice(&next);
    Ok(false)
}

/// The first installation lists the agents. Enter accepts the marked ones.
///
/// A closed or unreadable input accepts the current selection: the prompt never blocks setup.
pub(super) fn pick(home: &Path) -> Result<Vec<String>> {
    let detected = found(home);
    // With no agent found, offer all of them: the user may install one later.
    let mut picked = if detected.contains(&true) {
        detected.clone()
    } else {
        vec![true; HOSTS.len()]
    };
    let mut out = io::stdout().lock();
    for _ in 0..12 {
        writeln!(out, "Install Marshal for which coding agents?")?;
        for (index, (_, name, _)) in HOSTS.iter().enumerate() {
            writeln!(
                out,
                "  {}. [{}] {:<12} {}",
                index + 1,
                if picked[index] { 'x' } else { ' ' },
                name,
                if detected[index] {
                    "found"
                } else {
                    "not found"
                }
            )?;
        }
        write!(
            out,
            "Type numbers to switch (such as 1 3), a for all, n for none, or Enter to continue: "
        )?;
        out.flush()?;
        let mut answer = String::new();
        if io::stdin().lock().read_line(&mut answer).unwrap_or(0) == 0 {
            writeln!(out)?;
            break;
        }
        match toggle(&answer, &mut picked) {
            Ok(true) if picked.contains(&true) => break,
            Ok(true) => writeln!(out, "Select at least one agent.")?,
            Ok(false) => {}
            Err(message) => writeln!(out, "{message}. Use the numbers 1 to {}.", HOSTS.len())?,
        }
    }
    ensure!(
        picked.contains(&true),
        "No coding agent selected. Pass --hosts, such as --hosts codex,claude."
    );
    Ok(HOSTS
        .iter()
        .zip(&picked)
        .filter(|(_, on)| **on)
        .map(|((id, _, _), _)| (*id).to_owned())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_switch_hosts_by_number_name_or_group() {
        let mut picked = vec![true, false, false, false, false, false];
        assert_eq!(toggle("2, 3\n", &mut picked), Ok(false));
        assert_eq!(picked, [true, true, true, false, false, false]);
        assert_eq!(toggle("agy opencode", &mut picked), Ok(false));
        assert_eq!(picked, [false, true, true, false, false, true]);
        assert_eq!(toggle("none 4", &mut picked), Ok(false));
        assert_eq!(picked, [false, false, false, true, false, false]);
        assert_eq!(toggle("ALL", &mut picked), Ok(false));
        assert!(picked.iter().all(|on| *on));
        assert_eq!(toggle("\n", &mut picked), Ok(true));
    }

    #[test]
    fn a_bad_answer_changes_nothing() {
        let mut picked = vec![true, false, false, false, false, false];
        assert_eq!(toggle("2 7", &mut picked), Err("Unknown choice: 7".into()));
        assert_eq!(toggle("0", &mut picked), Err("Unknown choice: 0".into()));
        assert_eq!(picked, [true, false, false, false, false, false]);
    }
}
