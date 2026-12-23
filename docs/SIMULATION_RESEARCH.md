# Simulation research and architecture gate

## GF 115.02 client evidence

The local executable and DataCenter match the SHA-256 values recorded for GF 115.02 x64 and DataCenter revision `387463`. The client executable is a 24,069,176-byte PE32+ image. The static PE resource inventory found nine entries, including six icons, an icon group, version information and a manifest. This inventory covers the resource table and does not establish movement, rendering or network timing. [Verified client](STATUS.md#verified-target-client)

The installed `S1Game` tree contains 8,542 GPK files, 3,376 GMP files, 93 TFC files, 10 U files, 3 UPK files, 48 BIK files and 14 USM files. One alphabetically first sample per extension was checked. The GPK, GMP, TFC, U and UPK samples share the first four bytes `C1 83 2A 9E`. Their following bytes differ. The BIK and USM samples begin with `BIKi` and `CRID`. These checks identify signature families. Object layouts, placement and collision completeness, animation notification bindings and runtime consumption within each family remain open.

The Party Window UI package was re-extracted from the verified installation. Its movie hash and freshly decompiled ticker and cooldown widget scripts match the retained copies. The widget observer requests a 200 ms interval while it has subscribers and computes elapsed display time from a local clock using supplied remaining and total durations. This is the requested presentation interval in static UI code. The actual frame presentation interval and action eligibility still need runtime confirmation.

| Area | Evidence and scope | Open question |
|---|---|---|
| Movement | GF packet layouts and headless tests cover movement updates and peer notification. The Rust movement handler updates the session and online registry on packet arrival. | Measure input, displayed motion, correction and peer arrival separately on the GF desktop. Client prediction and native replication cadence remain unverified. |
| Skills and effects | DataCenter supplies some declared cast, targeting and animation timings. Rust keeps per-session action deadlines and sends action and impact packets separately. | Match the client's animation event and visible hit to the authoritative outcome. Establish which timings are authored and which arise from dispatch or presentation. |
| NPC and instance state | Rust owns NPC health, decisions and spawn state. Shared and solo spaces filter the same registry. The client receives entity and topology updates. | Measure wake delay, CPU cost and tail latency under simultaneous combat and multiple isolated spaces. Record GF presentation separately. |
| Persistence | Rust commits quest steps and effects in SQLite transactions. Character location and vitals are also saved when a visit ends. | Measure persistence queue wait and work time independently of simulation and packet writes. Hold transaction and reconnect behavior constant across candidates. |

## Rust baseline

- The game executable schedules NPC work on a nominal 200 ms Tokio interval. Vitals run every tenth iteration. The NPC interval uses the locked Tokio version's default burst catch-up behavior. NPC updates read the standard monotonic clock. Session deadlines use Tokio's monotonic clock, so pausing Tokio time alone does not advance the NPC clock in a deterministic test. [Server loop](../crates/server/src/main.rs) · [NPC registry](../crates/server/src/game/npcs.rs)
- Each connection owns its mutable visit state. The connection loop multiplexes pending combat, effect, gathering and work deadlines with inbound frames and bounded peer mailboxes. Movement forwarding can enqueue a frame immediately after validated input. The recipient connection owns encryption and socket writes. This is a distinct path from the periodic NPC loop. [Session dispatch](../crates/server/src/frontend/session/dispatch.rs) · [Peer forwarding](../crates/server/src/handlers/peers.rs)
- The integration fixture uses an 80 ms NPC interval. It covers behavior and ordering. The transport performance example separately measures TCP echo, storage and serialization. Timing tests for the shipped server use the 200 ms production loop. [Integration fixture](../crates/server/tests/scenarios/main.rs) · [Performance example](../crates/server/examples/perf.rs)

## Encrypted loopback baseline

The Release Rust server at commit `704e997` loaded the generated GF catalog without a world-content overlay. Each scenario collected 120 samples in each of three trials. The probes waited approximately 10 ms between samples and timed from just before writing to after decrypting the corresponding frame using a monotonic clock. The single-client movement probe sent a location update followed by a ping and used the pong as a barrier for read and dispatch order. The two-client probe timed movement from the sender before write through `S_USER_LOCATION` on a separate observer connection. Both characters occupied the same shared zone. The observer checked the expected X coordinate for each sample.

| Scenario | p50 across trials | p95 across trials | p99 across trials |
|---|---:|---:|---:|
| Idle ping | 110–116 µs | 164–169 µs | 173–204 µs |
| Movement followed by ping | 172–178 µs | 253–285 µs | 314–402 µs |
| Movement received by peer | 123–135 µs | 188–218 µs | 221–243 µs |

These are local transport and handler measurements. Actual GF frame timing and behavior under representative concurrent load remain open.

## Combat deadlines and private instances

The production server can record three monotonic timestamps per event when `TERA_TIMING_TRACE_PATH` is set. For damage events these are the stored due time, dispatch start and the timestamp immediately after the HP update. For NPC ticks they are the scheduled interval wake, entry after acquiring the NPC registry lock and the end of the tick including scheduled vitals work. The server buffers up to 65,536 samples and writes the CSV on graceful shutdown. The CSV records event type, shared or solo scope, zone and timestamps. Its final row contains the dropped sample count. Ordinary operation does not allocate the trace or read the extra timing clocks.

The reproducible fixture uses the Release Rust server with synthetic data, one character and one NPC per private instance, and the same configured hit delays for all loads. The player's attack has a 90 ms impact delay. The NPC attack has a 350 ms impact delay and is evaluated by the nominal 200 ms NPC loop. Each round starts one player cast per instance, verifies its target and damage through the encrypted connection and waits for the corresponding action to end. A new process and SQLite database are used for each trial.

```powershell
cargo build --release --locked -p tera-server
python benchmarks/combat_deadlines.py --output data/combat-deadlines
```

By default this runs three trials each with 1, 8 and 32 instances and 24 rounds per trial. It writes raw CSV files and a summary with p50, p95, p99 and max. The command accepts `--instances`, `--trials` and `--rounds` to change the workload. Use a new output directory. Counts and scope are checked before a trial is summarized. Damage times describe authoritative server state. Socket delivery and GF desktop presentation require separate measurements.

The table gives the range of p95 values across three trials for each instance count. Latencies are in milliseconds. Each trial used 24 player casts per instance.

| Private instances | Player hits | NPC hits | Player hit due to HP update | NPC hit due to HP update | NPC tick processing |
|---:|---:|---:|---:|---:|---:|
| 1 | 72 | 12 | 4.92–6.02 | 55.75–59.07 | 0.22–0.24 |
| 8 | 576 | 112 | 4.66–6.44 | 58.19–59.70 | 0.45–0.51 |
| 32 | 2,304 | 454 | 4.77–6.10 | 58.28–60.39 | 1.17–2.25 |

NPC tick processing measures the interval from registry-lock acquisition to tick completion. At 32 instances the p95 from the intended tick wake to that lock acquisition was 14.48–15.30 ms. Across the baseline trials the p95 from NPC hit dispatch to HP update was at most 1 µs. The NPC hit overshoot was concentrated before the per-attack dispatch started. The fixture uses one NPC per instance. Dense encounters and production-sized load remain to be measured.

A control changed only the NPC hit delay to 400 ms and repeated the same three trials with 32 instances. Across 409 NPC hits, p95 overshoot rose to 198.48–204.17 ms. The nominal 200 ms updates can inspect an attack just before its deadline and leave it until the following tick. The result supports testing NPC impact deadlines independently of NPC perception and chase updates. This is a scheduling hypothesis for the current Rust runtime. The fixture does not establish a GF server timing target or select an entity backend.

### NPC impact deadline prototype

Set `TERA_NPC_IMPACT_DEADLINES=1` to enable the experimental path. The existing NPC loop owns a min-heap of pending impacts and waits for the earliest valid deadline alongside its 200 ms update timer. An entry carries the NPC ID, active action ID and due time. Dispatch rechecks the attack and the target's current world, visibility, life and range. The attack's consumed flag prevents duplicate damage. Perception, chase and action-end processing still run on the 200 ms loop. Action end waits for the impact attempt when both timers become ready together.

```powershell
python benchmarks/combat_deadlines.py --output data/impact-tick --instances 32 --npc-impacts tick --npc-hit-delay-ms 400
python benchmarks/combat_deadlines.py --output data/impact-deadline --instances 32 --npc-impacts deadline --npc-hit-delay-ms 400
```

The two modes share the same damage and packet path. In this stationary fixture, the harness requires one hit before every observed NPC action end and rejects duplicate or out-of-action hits. The queue stays within the current world registry ownership. Entity layout and scheduler ownership comparisons remain open.

On the same Release binary, each row compares three trials at 32 private instances. The latency is the range of trial p95 values from the scheduled NPC impact to the HP update, in milliseconds.

| Configured NPC impact delay | Impact checked on NPC tick | Impact scheduled at its deadline |
|---:|---:|---:|
| 350 ms | 59.92–60.90 | 12.46–13.64 |
| 400 ms | 198.41–208.72 | 10.31–11.11 |

With the 350 ms fixture, the independent scheduler also recorded p95 of 10.78–13.77 ms at one instance and 11.55–12.47 ms at eight instances. At 32 instances, the player-hit p95 ranged from 4.84 to 8.36 ms across the tick trials and 4.97 to 5.68 ms across the independent-deadline trials. The scenario tests one stationary NPC and one player per instance. It supports separating NPC impacts from perception and chase updates in this workload. Dense encounters, client presentation, action-end timing and host load still require separate verification before changing the default or choosing a simulation backend.

## NPC storage layout and the ECS question

`crates/server/src/game/npcs/tick_bench.rs` is an ignored benchmark of NPC perception storage. It spawns aggressive NPCs across shared world spaces and places each space's players out of range. Perception then scans every candidate on each tick with no state changes or packets. Four layouts do the same work:

- `registry`: the production `NpcRegistry::tick`.
- `aos`: only the perception checks, over the existing map of `SpawnedNpc` structs.
- `soa`: the same checks over parallel position, zone and radius vectors, the layout an ECS query iterates.
- `soa+bucket`: the parallel vectors with players grouped by world space.

```powershell
cargo test --release -p tera-server npc_tick_storage -- --ignored --nocapture
```

Each cell is the range of three runs of the mean of 40 ticks, in microseconds per tick (Release, Rust 1.93, Windows 11 desktop).

| Spaces × NPCs × players per space | NPCs | `registry` | `aos` | `soa` | `soa+bucket` |
|---|---:|---:|---:|---:|---:|
| 1 × 100 × 1 | 100 | 2.7–2.9 | 1.0–1.1 | 1.1–1.2 | 2.2 |
| 1 × 1,000 × 10 | 1,000 | 171–184 | 80–81 | 84–89 | 94–102 |
| 32 × 30 × 1 | 960 | 80–91 | 16–18 | 25–27 | 21–22 |
| 32 × 300 × 1 | 9,600 | 900–920 | 216–232 | 270–292 | 214–229 |
| 32 × 300 × 5 | 9,600 | 4,256–4,489 | 942–987 | 1,115–1,171 | 600–642 |
| 100 × 300 × 2 | 30,000 | 16,129–17,323 | 2,853–3,379 | 3,216–3,302 | 1,083–1,351 |

Parallel vectors were no faster than the existing structs. Each candidate check is dominated by the per-player visible-NPC hash lookup, not by loading NPC fields. Grouping players by space made the largest difference, about 3× at 100 spaces, because each NPC then checks only its own space's players. The production tick took four to six times as long as the same perception work alone. That time goes to the rest of the tick and needs a profile before it is attributed to a step. At 30,000 NPCs the tick takes 16–17 ms of the 200 ms period while holding the NPC registry and online player locks.

ECS storage would not reduce this cost. The measured gains come from indexing players by space and from the extra work in the tick. Both apply to the current registry.

### Profile and optimization

The [profiler](PROFILING.md) split the production tick by step. Perception took 69–71 % of the tick at 9,600 NPCs with five players per space and at 30,000 NPCs. Each idle NPC scanned every online player twice, once for the aggro radius and once for the alert radius, and checked the visible-NPC set before the distance. The NPC loop also collected every ID and looked each NPC up again, which took 20–43 % of the tick.

The tick now indexes player positions by world space once, under the player lock it already holds, and leaves out spaces without players whose NPCs are at peace. Each NPC makes one scan within its larger radius, checking distance before space, life and visibility. The nearest player within the larger radius is also the nearest within the smaller one whenever a player is inside it, so aggro and alert keep their previous targets. Ties still resolve to the lowest player ID. The loop iterates the NPC map directly.

Unprofiled microseconds per tick, three runs each:

| Spaces × NPCs × players per space | Before | After |
|---|---:|---:|
| 1 × 1,000 × 10 | 171–198 | 20.5–21.9 |
| 32 × 300 × 1 | 900–1,092 | 141–182 |
| 32 × 300 × 5 | 4,256–6,160 | 176–195 |
| 100 × 300 × 2 | 16,129–18,866 | 1,105–1,236 |

The production tick is now faster than the reference `aos`, `soa` and `soa+bucket` passes, because those still test visibility before distance. With profiling enabled at 30,000 NPCs, the remaining time is perception (28 %), patrol checks (16 %) and loop overhead (56 %), most of which is the profiler's own per-NPC clock reads.

## Public comparison

MHServerEmu at revision `1a309e5` uses a 20 Hz fixed update inside its game loop. Input is drained before the fixed update. The fixed step processes scheduled events, movement, physics, deferred lists and pending outbound messages. Its event scheduler visits millisecond buckets inside its logical frames. This gives a fixed-step comparison with finer logical event times than the step interval. [Game update](https://github.com/Crypto137/MHServerEmu/blob/1a309e526a74b2066ea6705e7ca4e17c4ba32489/src/MHServerEmu.Games/Game.cs#L326) · [Event buckets](https://github.com/Crypto137/MHServerEmu/blob/1a309e526a74b2066ea6705e7ca4e17c4ba32489/src/MHServerEmu.Games/Events/EventScheduler.cs#L149)

Its property collection delegates evaluation to typed expressions and applies bounds from the prototype. That is a separate design axis from entity storage and event dispatch. Compare property lookup, modifier application and invalidation under the same combat fixture for each storage candidate. [Property evaluation](https://github.com/Crypto137/MHServerEmu/blob/1a309e526a74b2066ea6705e7ca4e17c4ba32489/src/MHServerEmu.Games/Properties/PropertyCollection.cs#L1213)

## Timing fixtures for the architecture decision

Use the production Rust executable with a fixed catalog, fresh character data, the same event inputs and the same concurrent session layout for each backend. Record nominal deadline, actual dispatch start, dispatch completion and socket write completion as separate timestamps. Track enqueue-to-dispatch latency, backlog, missed deadlines, overshoot, CPU, RSS and event order.

| Fixture | Input and verification |
|---|---|
| Idle and movement | Warm up the loaded zone. Record idle ping round-trip time. Alternate two legal nearby positions. Use a second peer to record actual movement notifications. Check packet order and visibility through a zone crossing. |
| Combat | Start a skill with a declared delay against the same eligible target. Record logical due time, authoritative effect application and observer arrival. Test ordered deadlines with a fixed seed and with CPU load. |
| Independent instances | Enter multiple private spaces with the same scripted input. Verify isolation, progress after reconnect, teardown and that work in one space does not delay others beyond the measured budget. |
| Persistence and load | Repeat fixed movement and combat inputs while performing durable quest and inventory writes. Compare p50, p95, p99 and max latency along with completion order, CPU, memory and throughput. |

The decision remains open. Compare the current implementation with a conventional owner per region or instance, a standalone ECS, and a hybrid. For each, profile the densities at which a periodic scan, a deadline queue, or buckets pay off. Include cancellation after instance transfer, rescheduling, repeatable simultaneous-event order and bounded catch-up. Hold behavior tests and workloads constant. Record a choice only after the load, latency, determinism and migration comparisons. An injectable monotonic clock and explicit event order are shared requirements for the experiment.
