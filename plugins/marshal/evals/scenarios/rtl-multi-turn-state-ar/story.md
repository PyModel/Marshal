# Multi-turn state with mixed RTL/LTR tokens (Arabic)

`case.jsonl` is the Arabic (`ar`, `rtl`) multi-turn scenario paired with the
English control in `../rtl-multi-turn-state-en/`. It evaluates state
restatement, partial-success reporting, tangent suppression, and mixed RTL/LTR
readability across four turns.

## Validate and run

```sh
marshal run-scenario-eval validate evals/scenarios/rtl-multi-turn-state-ar
```

After approving provider spending, capture baseline and candidate runs with
`marshal run-scenario-eval run` and judge them with `marshal judge` using
`--cases evals/scenarios/rtl-multi-turn-state-ar/case.jsonl` as documented in
[evaluation guide](../../README.md).
