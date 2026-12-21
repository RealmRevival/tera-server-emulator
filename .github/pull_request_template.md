## What and why

<!-- What this changes and the observed problem or missing behaviour behind it. -->

## Evidence

<!-- Desktop observation, packet trace, footage or public documentation. Mark hypotheses as such. -->

## Checks

- [ ] Conventional Commit title (`feat(scope): ...`, `fix(scope): ...`)
- [ ] `cargo fmt --all`, `cargo test --workspace --locked` and `cargo clippy --workspace --all-targets --locked -- -D warnings` pass
- [ ] Tests cover the change (headless first)
- [ ] `docs/SESSION_HANDOFF.md`, `docs/STATUS.md` or other docs updated in this PR when behaviour changed
- [ ] No game files, databases, local paths, or binary addresses
