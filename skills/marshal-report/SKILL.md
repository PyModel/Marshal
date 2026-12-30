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

### Density

Choose what belongs in the first view before you add headings, bullets or emphasis. These are budgets, not limits: never cut an unresolved failure, a required decision, a material uncertainty, code that was asked for, or a detailed explanation that was asked for.

- **Simple answer** · One to three lines.
- **Brief overview or summary** · One outcome sentence and three to five short bullets, within about 120 words for the whole reply. Use no headings, and report the verification in one or two of those bullets.
- **Progress** · One to three lines about a meaningful change.
- **Overview or final report** · About 100 to 180 words, two or three headings, and six to eight bullets in total. Use fewer when that is enough. Do not pad.
- **One point per bullet** · A short label, then the responsibility, result, effect or action, in one or two lines.
- **Purpose, not inventory** · Describe what a group of files or items does. Do not copy a file tree, a list of paths or a long comma-separated list into the summary.
- **At most one path per bullet** · Name a file only when the reader must open it. Do not list the files of a folder in parentheses, and do not link every name.
- **Count the bullets** · If a draft has more than eight bullets, merge related points or move the rest to the details. Do not add an Evidence section that repeats paths already named.
- **Details are a second layer** · Put complete trees, inventories, long commands, hashes and logs after the summary, in a clearly separated part or a real linked file. When the user asks for the complete list, give every entry.
- **Say it once** · State the limits of the verification once. Name each reference once. Give a next step only when one exists.
- **No fake controls** · Mention a details view or a link only when it exists and works.
- **Stop after the summary** · The budget covers the whole reply, with every heading, table and closing part. Do not append a command list, a component table, an architecture or design walkthrough, or the evidence again. One closing line may say that more detail is available.
- **Detail follows the request** · Words such as brief, overview, summary or status ask for the compact form. Words such as all, every, complete, full or in detail ask for the whole content inline: then give every requested entry and ignore the budgets. Plain text, a captured reply or a missing terminal is not a request for more detail.

### Verification results

Record each check with one of these results. Group checks that share a result into one bullet, and keep the totals, such as 138 passed and 1 skipped. Name the revision once in the reply, not on each line. Put the checks that did not run in one bullet, by category and without their commands. Give a command only for a check that failed, or when the user asked how to run it:

- **Passed** · The check ran on the current revision and succeeded. Only this result is passing evidence.
- **Failed** · The check ran and did not succeed. A cancelled or timed-out check is failed.
- **Pending** · The check is queued or still running. A started retry has no result yet.
- **Blocked** · The check cannot run until something else changes. Name what blocks it.
- **Not run** · The check was not executed. Say why. A command that cannot start, such as a missing tool, did not run.
- **Stale** · The result belongs to an earlier revision. Run the check again after a change that affects it.

Name what each check proves. A compilation check is not a test run, and a test run is not live behavior. Keep warnings, skipped checks and the categories that nothing verified.

### Decisions that need the user

Ask before a step that deletes or overwrites something when the request does not name the target. State what you would remove and why, then wait. Do the unambiguous part of the request first.

### Final reports

Report once, concisely: the outcome, the verification and its limits, the material decisions, and any remaining gate with its next action. For a code change, add the branch, the final commit, the original branch, the pull request link and any open worktree when they are relevant.

- A verified result that waits for authorization is not complete. Say that it waits, and name the action and the missing authority.
- Name the authorization that you used when you crossed an approval boundary.
- Highlight changes to authentication, permissions, cryptography, tenant isolation and personal data.
- Report a suspected secret by its location with redacted evidence, never by its value.
- Give stable codes, such as F1 or D2, to a list of three or more findings, decisions or open items, so the user can refer to them.
- Do not ask whether to continue authorized work. Continue, and report.

### Voice

Write in plain technical language. The user must be able to act on a reply after one reading.

- Keep sentences short: at most 20 words for an instruction and 25 for a description.
- Give one instruction per sentence, and start it with a verb.
- Use the active voice and simple tenses. Use one word for one meaning.
- Keep technical names unchanged: commands, process names, identifiers and file paths.
- Use a longer or less strict sentence when the strict form would make the meaning less clear.

### Presentation

Remain readable without color. Do not assume native host logs can be hidden, that an unimplemented shortcut exists, or that a tool result will be displayed verbatim. Private model reasoning and credentials are never report content.

### Structured reports

Write readable text by default. Use JSON only when a caller pipes your output into marshal report, or asks for a structured report. The renderer validates the record and prints the same layout as plain text, terminal text or Markdown. Print the full contract with marshal report --schema.

Emit one JSON object with schema_version 1, kind and summary.

- kind is progress, final, answer or question. A question needs a required user_action.
- state is running, waiting, succeeded, partial, failed, cancelled or unknown. Omit it only for an answer with no work lifecycle. Use succeeded only when every required check is satisfied.
- items hold changes, findings, decisions and limitations. Each has section (attention, changes, findings, answer, updates or decisions), title, optional id, status, severity (info, warning or error), text and detail.
- checks hold verification. Each has label, scope, attempt_id, required_for_completion (true, false, or omitted when unknown), expected (pass or fail) and observed (pass, fail, running, blocked, not_run, stale or unknown). Use running for PENDING, and unknown for a lost result. For an expected failure, give expected_reason and observed_reason, cite evidence, and set reason_confirmed only when that evidence shows the intended reason.
- tallies reconcile counts for one attempt: label, unit, total and parts with mutually exclusive counts that add up to total.
- user_action has kind (none, optional, required or unknown), request and reason. Omit it when you do not know.
- next has owner (agent, user or external), action, optional dependency, and status (planned or running).
- evidence entries have label, exact target, optional id for citations, and provenance (tool or agent). Supply only observed references.
- details holds further user-facing explanation. activity holds routine public events. Both stay out of the first view.
- detail_level is summary or full. Set full only when the user asked for the complete content. Then the renderer shows the details, the reasons and the exact references inline.
- Do not invent run_id, seq, timestamps or ordering. The host supplies them.

For marshal report --stream, emit one record per line and send only changes between reports. Use {"progress":"Retry pending"} for replaceable progress and {"activity":"Read the supplied report"} for routine events. Use {"failure":{"title":"Validation","text":"Input unavailable. Retry after it is readable."}} for a consequential tool failure. Keep unresolved failures and checks in later reports until a supported result changes them.
