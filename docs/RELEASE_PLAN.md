# Release plan

**State: planned (M9).** Nothing has been released, there is no stable version, and there is no date. The version in the source is 0.1.0.

## What exists

| Part | State |
|---|---|
| The same image from the same source | Implemented: `python tools/ynot.py repro` builds twice and compares |
| Tests before every merge | Implemented: CI runs every check and boot test |
| Changelog | Implemented: [CHANGELOG.md](../CHANGELOG.md) |
| Tags for finished milestones | Planned. None exists yet |
| Signed images and verified boot | Planned (M8) |
| Installing, updating and recovering | Planned. Blocked by writable storage and signatures |

## Before a first public preview

- [ ] The licence is decided ([ADR 0005](DECISIONS/0005-licence-holding-position.md))
- [ ] The name and the symbol have been searched for conflicts
- [ ] The system has started on physical hardware that is not needed for anything else
- [ ] There is a way to report security problems privately, and someone who answers
- [ ] The release notes say what does not work

## Before a stable release

Everything above, and an independent security review, signed updates that can be undone, and a promise about which interfaces stay the same.
