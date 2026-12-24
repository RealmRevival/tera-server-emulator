# Working instructions

## Start here

Read `docs/SESSION_HANDOFF.md` first for the latest local setup, user preferences,
verified findings, and next investigation target. Update that handoff, roadmap/status and
relevant evidence notes in the same commit as the feature, fix or refactor they describe,
then push (directly on `main` for owner `saitatter`, or via PR for other contributors).

- **Never make a docs-only commit.** Documentation, handoff and status updates are always
  included in the commit of the change they document.
- **Committed handoff and session docs never exceed 200 lines.** Condense, or move older
  sessions to the gitignored `docs/SESSION_HISTORY.local.md`; git history keeps the rest.

Read `README.md`, `docs/STATUS.md`, `docs/PROTOCOL.md`, `docs/ARCHITECTURE.md`, and `ROADMAP.md` before resuming implementation.

Write and maintain all project documentation in English, as explicitly requested by the user.

## Public repository layout

`main` is the clean source-only publication branch under **GNU AGPL-3.0**. Keep game binaries, raw extracted client assets, `DataCenter` dumps, packet captures, SQLite databases, and local filesystem paths out of Git. Store machine-specific paths and local-only notes exclusively in gitignored files (e.g., `docs/LOCAL_NOTES.md`).

Goal: make the final official **TERA Online PC** client (**Gameforge EU `115.02` x64**) playable with an open-source local/LAN server emulator written in **Rust**, with **GPUI** for the Windows launcher. The C# solution was retired after the Rust port; Rust is the only implementation.

## Environment and configuration

- Configure the local GF `115.02` client path via `--client` or `TERA_CLIENT_EXE`, and the client DataCenter path via `TERA_DATACENTER_PATH` (default relative fallback: `client/S1Game/S1Data/DataCenter_Final_EUR.dat`).
- Keep machine-specific paths and local-only research notes in the gitignored `docs/LOCAL_NOTES.md`; never commit absolute local paths to tracked files.
- Rust toolchain: follow workspace.package.rust-version in Cargo.toml (`rustc --version`).

Use the `reverse-engineer-anything` skill for shipped binary analysis when needed. Do not spawn agents unless the user or an applicable skill explicitly asks for delegation.

## Runtime ownership

Use ServerConfig and spawn_server for in-process tests with isolated stores and ephemeral loopback ports. Await shutdown before reusing ports. Keep process signals and launcher stdin in the binary. The optional emulator-workspace skill helps compare projects. Builds and tests work without it.

## Evidence discipline

- Check the client SHA-256 in `docs/STATUS.md` before relying on build-specific opcodes or structures.
- The on-disk `TERA.exe` is packed (Themida). Do not assume static plaintext strings exist in the on-disk PE.
- Distinguish observed behavior, static reconstruction, and hypotheses. A completed crypto handshake is not login or gameplay; a server list entry is not character select.
- Write all code as original work under **AGPL-3.0**. Curated, compact gameplay and world tables in `assets/game` and `assets/world` (TSV) carry balance and world rules; never commit raw client dumps, binaries, decompiled code or binary addresses. Keep local-only research anchors in the gitignored `docs/LOCAL_NOTES.md`. Community projects (`tera-arise/arise`, `tera-toolbox/tera-data`, `almetica`, `tera-launcher-for-linux`) may be consulted as protocol documentation only.

## Implementation route

- Workspace: `Cargo.toml` (Rust 2024 edition, `cargo clippy -D warnings` policy).
- Crates: `crates/assets`, `crates/codegen`, `crates/crypto`, `crates/database`, `crates/datacenter`, `crates/launcher`, `crates/portal`, `crates/protocol`, `crates/server`.
- Launcher kit: `crates/launcher` depends on the shared [`emu-launcher`](https://github.com/RealmRevival/emu-launcher) crates from crates.io (`emu-launcher-core`, `emu-launcher-ui`). Change game-independent launcher code there, release it (a `v*` tag publishes to crates.io), then bump the version here. For simultaneous local work, use the untracked `.cargo/config.toml` `[patch.crates-io]` override described in that repository's README.
- **No hardcoded integer opcodes in server handlers**: always register opcodes by canonical name in `crates/server/src/handlers.rs` (`C_CHECK_VERSION`, `C_LOGIN_ARBITER`, etc.) and use the schema-generated packet types.
- **Databases of published releases must keep working**: a schema change that an older release's database cannot take needs a step in `crates/database/src/upgrade.rs`, with a test. The server saves a copy of the file before it changes anything. Schemas that no release had may change freely.
- **Headless tests first**: run `cargo test --workspace --locked` to verify crypto, serialization, opcode maps, and protocol flows before requesting a live client test.
- **Scenarios run on simulated time**: what a rule waits for goes by `tokio::time::Instant` or the clock of the store (`Clock::now`, `Clock::now_ms`), never by `std::time::Instant` or `SystemTime`. A test may then wait an hour at no cost. New scenarios build their world with `Setup` and the helpers of `crates/server/tests/scenarios/kit.rs`.
- **Never launch GUI executables (`TERA.exe` / `tera-launcher`) from agent background sessions**: processes started in the agent's non-interactive session do not display their window on the user's desktop. Start only headless servers (`tera-server`, `tera-portal`) and let the user run `tera-launcher` from their desktop PowerShell.

## Mandatory Agent Collaboration & Synchronization Rule

Until the server emulator implementation is complete:
- **10-Minute Git Sync Cycle**: During active work (once a remote `origin` is configured), check for remote changes every **10 minutes** with `git fetch origin` and integrate upstream changes cleanly. For repository owner `saitatter`, commit and push verified changes **directly to `main`** without creating a separate PR. Other contributors push to feature branches and open/update a PR targeting `main`.
- **Semantic Commit Name Convention**: All git commits MUST strictly use the Semantic Commit / Conventional Commits format (`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `chore:`, `ci:`, etc.) with an optional scope and a clear imperative description (e.g., `feat(protocol): add GF 115.02 login packets`, `fix(crypto): set expanded_key[0] to 128 in Pike cipher`, `docs(handoff): record first live handshake`).
- **Contributors & Branch Protection**: Force pushes (`git push --force`) are strictly prohibited on `main`. Owner `saitatter` works and pushes directly on `main` (no separate PRs required); other contributors must contribute via feature branches and Pull Requests (PRs).
- **Never Overwrite or Lose Progress**: Always rebase cleanly, verify `cargo build --workspace` and `cargo test --workspace`, and never perform destructive resets. Keep documentation in English and keep all evidence updated.

## Known gaps

See `docs/STATUS.md` and `ROADMAP.md` for the current state. Structural gaps worth knowing before you start:

- The server loads a prebuilt runtime catalog (`data/game_data`, made with `tera-datacenter extract` and `catalog` from the client DataCenter); it does not read `DataCenter_Final_EUR.dat` itself.
- Many quest task kinds the GF client data strips (condition, branch, escort, dungeon events) are not modelled yet.
- Peer replication, parties and the LAN flow have headless tests but little multi-client desktop verification.

Update status/protocol/roadmap when milestones are actually verified. Gameplay requires observed character/map control and persistent state, not a splash screen or server list.

## Shared Rust libraries

Shared server crates live in [`RealmRevival/emu-kit`](https://github.com/RealmRevival/emu-kit):
`emu-runtime` (listener lifecycle and managed shutdown), `emu-testkit` (loopback test utilities),
`emu-assets` (TSV parsing), `emu-telemetry` (optional profiling), `emu-reporting` (playtest and
coverage reports), and `emu-gm-bridge` (HTTP JSON GM bridge wire contract).
Change generic code upstream in `emu-kit` first, pin the reviewed Git revision in Cargo.toml
and commit Cargo.lock. Keep game protocols, schemas and gameplay here.

## Verification and release

Run cargo fmt --all -- --check, cargo build --workspace --locked,
cargo test --workspace --locked and cargo clippy --workspace --all-targets --locked -- -D warnings.
Also run cargo run --locked -p tera-codegen -- progress --check.
Before every release run the tests that CI cannot, those on the data of the client:
cargo run --locked -p tera-codegen -- real-data --datacenter <DataCenter_Final_EUR.dat>. It builds a
new catalog in target/real-data and runs every ignored test on it. During work, --catalog <directory>
or TERA_TEST_CATALOG saves that build. All of them have to pass before the tag. A new test that needs
the client is #[ignore = "requires a local GF catalog"] and reads TERA_TEST_CATALOG.
The CI result job aggregates checks. A version tag publishes a release.
Keep the updater package names and SHA256SUMS.txt stable.
