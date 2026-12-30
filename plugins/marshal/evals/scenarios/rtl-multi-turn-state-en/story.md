# Multi-turn state with mixed technical tokens (English control)

`case.jsonl` is the English (`en`, `ltr`) control scenario paired with
`rtl-multi-turn-state-fa` and `rtl-multi-turn-state-ar`. It tests state
restatement across four turns, partial-success reporting, tangent suppression,
and visible completion while carrying embedded file paths and shell commands.

## Validate and run

```sh
marshal run-scenario-eval validate evals/scenarios/rtl-multi-turn-state-en
```

After approving provider spending, capture baseline and candidate runs with
`marshal run-scenario-eval run` and judge them with `marshal judge` using
`--cases evals/scenarios/rtl-multi-turn-state-en/case.jsonl` as documented in
[evaluation guide](../../README.md).
