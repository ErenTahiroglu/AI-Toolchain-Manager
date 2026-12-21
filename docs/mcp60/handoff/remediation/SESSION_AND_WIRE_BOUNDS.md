# Session and wire-bound measurements (RT-04, RT-05; run 48197285155)

## Session bounds (RT-04, `atm-mcp/src/guard.rs`, `Limits::DEFAULT`)

Unit tests in `atm-mcp/src/guard.rs`, green on both runners:
`rt04_admission_waits_for_a_free_slot`, `rt04_a_request_with_an_active_id_is_dropped`, `rt04_an_unanswered_slot_expires`,
`rt04_a_stdout_that_is_not_read_ends_the_session_in_bounded_time`, `rt04_a_rejection_reply_to_a_stuck_stdout_ends_the_session`.
The bounds apply per session, to every tool, the proposal status tool included. The built-process tests (`tests/process.rs`) cover the proposal status tool in the P2-01 wire cases, not the RT-04 cases.

## Derived wire bounds (RT-05, `tests/wire_bounds.rs`; longest ids a 16 KiB frame can carry)

| Answer class | Measured worst line (bytes) | Derived bound |
|---|---|---|
| search | 25,842 | 65,438 |
| get | 19,726 | 40,862 |
| runtime status | 17,790 | 22,430 |
| checkpoint v1 | 17,854 | 22,430 |
| checkpoint v2 not assessed | 18,008 | 28,574 |
| checkpoint v2 success | 20,208 | 28,574 |
| proposal | 17,836 | 22,430 |
| **proposal status reported (RT-07)** | 19,358 | 22,430 |
| **proposal status not assessed (RT-07)** | 17,350 | 22,430 |
| tool error | 16,301 | 22,430 |
| `tools/list` result (7 tools) | 28,727 | cap 32,768 |

Real process (`tests/process.rs`, `WIRE_BYTES`): `tools/list` 28,761 bytes with a short id, 43,762 with the longest plain or escaped
id; `atm_proposal_status_v1` largest structured answer 1,328 bytes (cap 2,048). Not enforced at run time: no host contract asks for a
whole-line limit.

`tools/list` grew from 20,775 (six tools) to 28,727 bytes: the seventh tool and the closed v2 schema (RT-10). This is why the cap went
from 24 KiB to 32 KiB.
