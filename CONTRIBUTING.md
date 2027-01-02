# Contributing

## Project rules

1. Never present another operating system's kernel as ours.
2. Never add dummy functionality to satisfy a milestone.
3. Never claim hardware compatibility without testing on that hardware.
4. Never weaken security to release sooner.
5. Never discard working functionality without documented approval.
6. Never change the architecture without a decision record and an impact assessment.
7. Never commit signing keys, credentials or other secrets.
8. Never install experimental builds on a machine you depend on.
9. Never claim native desktop or mobile support on the basis of responsive web rendering.
10. Keep documentation, test reports and genuine screenshots with the code.

## Making a change

1. Branch from `main`.
2. Add tests. Logic that does not touch hardware belongs in `kernel/core`, where it can be tested on the host. Protections and fault handling need a boot test.
3. Every `unsafe` block needs a `SAFETY` comment that says why it is sound. The lints enforce this.
4. Run `python tools/ynot.py ci`. It must pass.
5. Update the documentation the change affects, and `CHANGELOG.md`.
6. Open a pull request.

Changing the layout or meaning of anything in `boot/protocol` requires incrementing its `VERSION`.

## Decision records

Architectural decisions go in `docs/DECISIONS/NNNN-title.md` with the status, context, decision and consequences. Do not rewrite an accepted record: add a new one that supersedes it.

## Definition of done

A milestone is complete when all of these exist:

- it compiles without warnings, and boots;
- its subsystems initialise correctly and handle failure;
- automated tests pass, with a saved report;
- the build is reproducible from the written instructions;
- known limitations are documented;
- the change has been reviewed;
- a snapshot in `docs/SNAPSHOTS/` records real output, the commit and the environment.

Concept artwork never goes in `docs/SNAPSHOTS/` or `assets/system-snapshots/`. Logos follow the [brand guidelines](assets/branding/BRAND_GUIDELINES.md).
