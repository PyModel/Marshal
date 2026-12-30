//! Calls to a configured agent: prompt delivery, reply parsing, retries and spending.
use super::{file_error, neutral_cwd, process};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command, thread, time::Duration};

pub(crate) const MAX_BUDGET: f64 = 25.0;

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Delivery {
    /// The last argument, with no protection from a prompt that looks like a flag.
    #[default]
    Argument,
    /// The last argument, after `--`.
    Separator,
    Stdin,
}

#[derive(Deserialize)]
pub(crate) struct Runner {
    pub(crate) command: Vec<String>,
    response_format: Option<String>,
    budget_flag: Option<String>,
    #[serde(default)]
    pub(crate) prompt_delivery: Delivery,
}

pub(crate) struct Reply {
    pub(crate) text: String,
    pub(crate) usage: Value,
    pub(crate) cost: Value,
    /// Cost of the failed attempts before this reply.
    pub(crate) wasted: f64,
    error: Option<String>,
}

pub(crate) struct Budget {
    limit: f64,
    pub(crate) spent: f64,
    /// False once any call finishes without a dollar cost.
    pub(crate) complete: bool,
}

impl Budget {
    pub(crate) fn new(limit: f64) -> Result<Self> {
        ensure!(
            limit > 0.0 && limit <= MAX_BUDGET,
            "--budget-usd must be greater than 0 and no more than 25"
        );
        Ok(Self {
            limit,
            spent: 0.0,
            complete: true,
        })
    }

    /// Round down to the precision of the budget flag, so that a call never gets more.
    fn remaining(&self) -> f64 {
        ((self.limit - self.spent) * 1e4).floor() / 1e4
    }

    pub(crate) fn exhausted(&self) -> bool {
        self.remaining() <= 0.0
    }

    fn charge(&mut self, cost: &Value) -> Result<f64> {
        if cost.is_null() {
            self.complete = false;
            return Ok(0.0);
        }
        let amount = cost
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .context("invalid total_cost_usd")?;
        self.spent += amount;
        Ok(amount)
    }
}

/// Fingerprint of everything that determines a result, for safe reuse on a rerun.
pub(crate) fn fingerprint(inputs: &Value) -> String {
    Sha256::digest(inputs.to_string().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// Claude sometimes emits a version notice after its first JSON document.
pub(super) fn first_document(output: &str) -> Result<Value> {
    serde_json::Deserializer::from_str(output.trim_start())
        .into_iter::<Value>()
        .next()
        .context("Expecting value: line 1 column 1 (char 0)")?
        .map_err(Into::into)
}

/// Claude can report a failure, such as an exhausted budget, with exit status 0.
pub(super) fn claude_failed(payload: &Value) -> bool {
    payload["is_error"] == true
        || payload["subtype"]
            .as_str()
            .is_some_and(|s| s.starts_with("error"))
}

fn parse_response(output: &str, response_format: &str) -> Result<Reply> {
    let mut reply = Reply {
        text: String::new(),
        usage: json!({}),
        cost: Value::Null,
        wasted: 0.0,
        error: None,
    };
    match response_format {
        "text" => reply.text = output.trim().to_owned(),
        "claude-json" => {
            let payload = first_document(output)?;
            reply.text = match &payload["result"] {
                Value::String(s) => s.trim().to_owned(),
                Value::Null => String::new(),
                v => v.to_string(),
            };
            if !payload["usage"].is_null() {
                reply.usage = payload["usage"].clone();
            }
            reply.cost = payload["total_cost_usd"].clone();
            if claude_failed(&payload) {
                let subtype = payload["subtype"].as_str().unwrap_or("is_error");
                reply.error = Some(if reply.text.is_empty() {
                    subtype.to_owned()
                } else {
                    format!("{subtype}: {}", reply.text)
                });
            }
        }
        "codex-jsonl" => {
            for line in output.lines().filter(|s| !s.trim().is_empty()) {
                let event: Value = serde_json::from_str(line)?;
                match event["type"].as_str() {
                    Some("item.completed") if event["item"]["type"] == "agent_message" => {
                        if let Some(msg) = event["item"]["text"].as_str() {
                            reply.text = msg.trim().to_owned();
                        }
                    }
                    Some("turn.completed") => {
                        if let Some(u) = event.get("usage") {
                            reply.usage = u.clone();
                        }
                    }
                    Some("turn.failed") => {
                        let detail = event["error"]["message"].as_str().unwrap_or("no detail");
                        reply.error = Some(format!("turn.failed: {detail}"));
                    }
                    _ => {}
                }
            }
        }
        _ => bail!("Unsupported response format: {response_format}"),
    }
    if reply.text.is_empty() && reply.error.is_none() {
        reply.error = Some("empty response".into());
    }
    Ok(reply)
}

impl Runner {
    pub(crate) fn load(config: &Path, name: &str) -> Result<Self> {
        let text = fs::read_to_string(config).map_err(|error| file_error(config, &error))?;
        let config: Value = serde_json::from_str(&text)?;
        let runner = config
            .get(name)
            .with_context(|| format!("Unknown runner: {name}"))?;
        let runner: Self = serde_json::from_value(runner.clone())?;
        ensure!(!runner.command.is_empty(), "Runner command is empty");
        Ok(runner)
    }

    pub(crate) fn format(&self) -> &str {
        self.response_format.as_deref().unwrap_or("text")
    }

    pub(crate) fn metered(&self) -> bool {
        self.format() == "claude-json"
    }

    fn call(
        &self,
        prompt: &str,
        delivery: Delivery,
        remaining: f64,
        timeout: Duration,
    ) -> Result<process::Captured> {
        let (exe, args) = self
            .command
            .split_first()
            .context("Runner command is empty")?;
        let cwd = neutral_cwd()?;
        let mut command = Command::new(exe);
        command.args(args).current_dir(cwd.path());
        if let Some(flag) = self.budget_flag.as_ref().filter(|s| !s.is_empty()) {
            command.args([flag, &format!("{remaining:.4}")]);
        }
        let input = match delivery {
            Delivery::Stdin => Some(prompt),
            Delivery::Separator => {
                command.args(["--", prompt]);
                None
            }
            Delivery::Argument => {
                ensure!(
                    !prompt.starts_with('-'),
                    "Prompt starts with '-' and the runner could read it as a flag; set prompt_delivery to \"stdin\" or \"separator\" in the runner configuration"
                );
                command.arg(prompt);
                None
            }
        };
        process::run(&mut command, input, timeout).map_err(|err| file_error(Path::new(exe), &err))
    }

    /// Call the agent until `accept` takes a reply, the retries run out, or the budget does.
    /// A successful exit with a malformed envelope is a configuration error and is not retried.
    pub(crate) fn request<T>(
        &self,
        prompt: &str,
        delivery: Delivery,
        retries: u32,
        timeout: Duration,
        budget: &mut Budget,
        accept: impl Fn(&Reply) -> Result<T>,
    ) -> Result<(T, Reply)> {
        let mut wasted = 0.0;
        for attempt in 0..=retries {
            let captured = self.call(prompt, delivery, budget.remaining(), timeout)?;
            let detail = if let Some(status) = captured.status {
                let stdout = String::from_utf8(captured.stdout)?.replace("\r\n", "\n");
                let parsed = parse_response(&stdout, self.format());
                let mut cost = 0.0;
                if let Ok(reply) = &parsed {
                    cost = budget.charge(&reply.cost)?;
                } else {
                    budget.complete = false;
                }
                let detail = if status.success() {
                    let mut reply = parsed?;
                    match reply.error.take() {
                        Some(error) => error,
                        None => match accept(&reply) {
                            Ok(value) => {
                                reply.wasted = wasted;
                                return Ok((value, reply));
                            }
                            Err(err) => format!("{err:#}"),
                        },
                    }
                } else {
                    let stderr = String::from_utf8_lossy(&captured.stderr);
                    let text = parsed.map(|reply| reply.text).unwrap_or_default();
                    [text.as_str(), stderr.trim(), stdout.trim()]
                        .into_iter()
                        .find(|s| !s.is_empty())
                        .map_or_else(|| status.to_string(), str::to_owned)
                };
                wasted += cost;
                detail
            } else {
                budget.complete = false;
                format!("timed out after {} s; call cost unknown", timeout.as_secs())
            };
            let exhausted = attempt < retries && budget.exhausted();
            if attempt == retries || exhausted {
                let cmd = shlex::try_join(self.command.iter().map(String::as_str))?;
                bail!(
                    "Runner failed after {} attempts ({cmd}){}; reported cost so far: ${:.4}\n{detail}",
                    u64::from(attempt) + 1,
                    if exhausted {
                        "; budget exhausted, not retrying"
                    } else {
                        ""
                    },
                    budget.spent
                );
            }
            eprintln!(
                "attempt {} failed, retrying: {detail}",
                u64::from(attempt) + 1
            );
            thread::sleep(Duration::from_secs((1u64 << attempt.min(3)).min(5)));
        }
        bail!("Invalid retry count")
    }
}
