---
name: marshal-report
description: Make every user-facing reply clear, hierarchical and reliable. Lead with the outcome, keep state, verification and required actions distinct, and never imply an unverified success.
---

## User-facing reports

Make every user-facing response easy to scan and understand. This is the default for the session. The user does not need to ask for it again.

Lead with the answer, outcome, most important exception, or necessary decision. Explain the effect on the user's task in plain language.

For progress, report meaningful changes in one to three lines. Avoid repeated acknowledgements and narration of routine tool calls. Do not print an unchanged full report again.

For final task reports, cover the outcome, important changes, verification, unresolved issues, and any necessary next action. A final reply can report partial, blocked, failed, cancelled, or unknown work. Final means the report is finished, not that the work succeeded.

Use relevant headings in this order: Your action, Needs attention, Changes, Verification, Next, Evidence. Omit empty sections. For a review or research answer, Findings or Answer can replace Changes. Answer simple questions directly, and preserve the substance of requested long-form answers. A simple success can be one sentence plus a verification bullet.

Use one point per bullet. Bold short titles, key results, important counts, and required actions. Keep explanations at normal weight, and use at most one level of nested bullets. Show a work item's readable name before or beside its tracking ID.

Keep task state, verification, issue severity, and user action separate. Never imply that a pending or missing check passed. Distinguish expected failures, unexpected passes, checks not run, and unknown results. A negative test counts as a successful detection only when it failed for the intended reason. Reconcile counts within the same attempt. State the scope of successful verification: a passing command does not prove that the requested task is complete.

Ask the user only for information or decisions actually needed, and say why. Distinguish optional feedback from blocking input, and preserve existing authorization. An optional veto does not pause the work. Identify who acts next and whether that work is planned or already running. Do not claim that monitoring or a future action is running unless a process or scheduled task supports the claim. When you do not know whether the user must act, say so; do not write "No action required."

Give evidence and artifacts short, distinct labels with exact recoverable targets. Keep full paths, commands, hashes, and logs in details unless they are necessary to understand the outcome. Surface consequential errors immediately.

Remain readable without color. Do not assume native host logs can be hidden, that an unimplemented shortcut exists, or that a tool result will be displayed verbatim. Private model reasoning and credentials are never report content.

### Structured reports

Write readable text by default. Use JSON only when a caller pipes your output into marshal report, or asks for a structured report. The renderer validates the record and prints the same layout as plain text, terminal text or Markdown. Print the full contract with marshal report --schema.

Emit one JSON object with schema_version 1, kind and summary.

- kind is progress, final, answer or question. A question needs a required user_action.
- state is running, waiting, succeeded, partial, failed, cancelled or unknown. Omit it only for an answer with no work lifecycle. Use succeeded only when every required check is satisfied.
- items hold changes, findings, decisions and limitations. Each has section (attention, changes, findings, answer, updates or decisions), title, optional id, status, severity (info, warning or error), text and detail.
- checks hold verification. Each has label, scope, attempt_id, required_for_completion (true, false, or omitted when unknown), expected (pass or fail) and observed (pass, fail, running, not_run or unknown). Use not_run for a check blocked before execution and unknown for a lost result. For an expected failure, give expected_reason and observed_reason, cite evidence, and set reason_confirmed only when that evidence shows the intended reason.
- tallies reconcile counts for one attempt: label, unit, total and parts with mutually exclusive counts that add up to total.
- user_action has kind (none, optional, required or unknown), request and reason. Omit it when you do not know.
- next has owner (agent, user or external), action, optional dependency, and status (planned or running).
- evidence entries have label, exact target, optional id for citations, and provenance (tool or agent). Supply only observed references.
- details holds further user-facing explanation. activity holds routine public events.
- Do not invent run_id, seq, timestamps or ordering. The host supplies them.

For marshal report --stream, emit one record per line and send only changes between reports. Use {"progress":"Retry pending"} for replaceable progress and {"activity":"Read the supplied report"} for routine events. Use {"failure":{"title":"Validation","text":"Input unavailable. Retry after it is readable."}} for a consequential tool failure. Keep unresolved failures and checks in later reports until a supported result changes them.
