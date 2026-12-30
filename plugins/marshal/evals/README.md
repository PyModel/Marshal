# Evaluation fixtures

From the repository root, run `marshal run-evals validate`. Use
`marshal run-evals plan --trials 1` to inspect the baseline and candidate cases.
Validate a scenario offline with `marshal run-scenario-eval validate plugins/marshal/evals/scenarios/persistence-topic-switch-stop`.

## Judge and score

Use a reviewed runner configuration for `marshal judge`. Run `marshal run-evals score`
on the resulting scores. The release gate fails unless the scores cover every case in
`--cases` for each trial. For costs and counts, use `marshal run-evals measure` on responses.
Runner commands execute local programs and may contact a model provider. Review the
configuration and budget before collecting responses. Keep real responses outside the checkout.

Both `run-evals run` and `judge` stop an agent call after `--timeout-seconds` and kill its
process group. A failed, empty or timed-out reply is retried up to `--retries` times.
`--budget-usd` limits the cost that the agent reports, over all attempts. The cost of a
call that times out is unknown, so also keep a spending cap at the provider.

A rerun reuses a row only when its `input_sha256` matches the current inputs. Use a separate
`--output` for each skill or runner version, because the judge rejects duplicate responses.

## Runner configuration

| Field | Meaning |
| --- | --- |
| `command` | Program and arguments |
| `response_format` | `text` (default), `claude-json` or `codex-jsonl` |
| `budget_flag` | Flag that receives the remaining budget in dollars |
| `prompt_delivery` | How `run-evals run` sends the prompt; see below |

- `stdin`: on standard input. Use this when the agent supports it.
- `separator`: as the last argument, after `--`.
- `argument` (default): as the last argument. A prompt that starts with `-` is rejected,
  because the agent could read it as a flag.

`marshal judge` always sends its prompt on standard input.
