# Contributing to tera-server-emulator

Thank you for your interest in contributing to **tera-server-emulator**.

## License & Data Policy

- All contributions are licensed under the **GNU Affero General Public License v3.0 (AGPL-3.0)** (see [LICENSE](LICENSE)).
- Every source file should carry the header `// SPDX-License-Identifier: AGPL-3.0-only`.
- Do **not** commit game files (`TERA.exe`, `DataCenter_Final_*.dat`, `.gpk`/`.pak` assets, or decrypted dumps).
- Gameplay and world tables belong in `assets/game` and `assets/world` as compact, curated TSV files.

## Commit Convention

All commits must follow **Conventional Commits** (`type(scope): imperative summary`):

- `feat(protocol): ...` — new protocol packets, handlers, or gameplay systems
- `fix(crypto): ...` — bug fixes
- `refactor(server): ...` — structural improvements without behavior changes
- `test(protocol): ...` — unit or headless integration tests
- `docs(handoff): ...` — documentation and session handoff updates
- `chore(build): ...` — build, tooling, or repository maintenance

## Workflow

1. Format Rust changes with the official `cargo fmt --all` command. CI checks the formatted workspace and runs Clippy. `git config core.hooksPath .githooks` enables a pre-commit format check.
2. Run `cargo test --workspace --locked` and `cargo clippy --workspace --all-targets --locked -- -D warnings`.
3. Keep all documentation and code comments in English.
4. Fill in the pull request template: what changed, the evidence behind it, and the checks.

## Branches and reviews

- `main` is protected by a repository ruleset: changes arrive through pull requests, the CI jobs must pass, one approving review from the code owner is required, and force pushes and deletion are blocked.
- The repository owner (`saitatter`) bypasses the ruleset and pushes verified commits directly to `main`.
- Everyone else works on a branch in a fork (or a feature branch) and opens a pull request targeting `main`. Keep pull requests focused; rebase on `main` rather than merging it in.
- Release tags (`v*`) can only be created by the owner.

## Issues

Use the issue forms: a bug report needs the emulator version, steps and logs; a feature request needs evidence of the official behaviour. Never attach game files, databases or account data. Report security problems privately (see [SECURITY.md](SECURITY.md)).

## Releases

The owner runs the tests on the data of the client (`cargo run --locked -p tera-codegen -- real-data --datacenter <DataCenter_Final_EUR.dat>`; CI has no client data), adds a `CHANGELOG.md` section, bumps the workspace version and tags `vX.Y.Z[-alpha]` on `main`; the release workflow builds the installer and the portable package and publishes them on GitHub Releases (marked Latest), where the launcher's updater finds them. `packaging/package.ps1 -Installer` builds both packages locally exactly as the workflow does; `packaging/release-notes.ps1` writes the notes: quick start, the changelog section, the commits since the previous tag by type and the checksums. TERA releases are alpha (`0.x.y-alpha`) until the roadmap's playable milestone.
