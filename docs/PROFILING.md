# Profiling

[emu-telemetry](https://github.com/RealmRevival/emu-telemetry) times named scopes in any crate. Disabled scopes cost one relaxed atomic load, so instrumentation stays in the code.

## Adding a scope

```rust
let _scope = emu_telemetry::scope!("npc.tick.perception"); // measured until dropped
let lock = emu_telemetry::scope!("npc.tick.lock_players");
let guard = players.lock().unwrap();
lock.stop(); // or end a scope early
let _route = emu_telemetry::span(handler.scope()); // name chosen at run time
```

Names are dot-separated paths. The report nests each scope under the name before its last dot, gives its share of the parent and adds a `(self)` row for parent time not covered by children. Use a fixed name per call site. `span` exists for names chosen at run time, such as handler groups, and takes a read lock.

Timing a scope reads the monotonic clock twice. Per-entity scopes, such as the per-NPC steps in `NpcRegistry::tick`, multiply the measured time several times over when profiling is on. They show where time goes, not the absolute cost. Compare the unprofiled time for absolute numbers.

## Running

- **Server:** set `TERA_PROFILE_PATH=data/profile.csv`. On graceful shutdown the server writes `scope,calls,total_us,mean_us,max_us` to that file and prints the report to stderr.
- **Tests and benchmarks:** call `emu_telemetry::reset()`, `enable(true)`, run the workload, `enable(false)`, then print `emu_telemetry::report()`. The NPC benchmark does this:

```powershell
cargo test --release -p tera-server npc_tick_storage -- --ignored --nocapture
```

## Instrumented scopes

| Scope | Measures |
|---|---|
| `npc.lock_npcs`, `npc.impacts.lock_npcs` | Wait for the NPC registry lock in the simulation task |
| `npc.tick` and its children | NPC tick: player lock, loot drops, player index, per-NPC respawn, patrol, perception, attack and engage steps |
| `npc.impacts` | Deadline-driven NPC impact dispatch |
| `npc.regenerate_vitals` | Out-of-combat regeneration every tenth tick |
| `session.request`, `session.route.<group>` | One client request and each handler group it reached |
| `session.combat_tick` | Per-connection combat deadline work |

The deadline trace (`TERA_TIMING_TRACE_PATH`, [Simulation research](SIMULATION_RESEARCH.md#combat-deadlines-and-private-instances)) records individual event latencies. Use it for scheduling questions and the profiler for where CPU time goes.

## Packet trace

Set `TERA_PACKET_TRACE_PATH` to a file under `data/` before starting the server, or before starting the launcher, because the managed server inherits its environment:

```powershell
$env:TERA_PACKET_TRACE_PATH = "data/packet-trace.tsv"
cargo run -p tera-launcher -- --client <path-to-TERA.exe>
```

The server writes one TSV line per frame: milliseconds since start, connection number, direction (`C` from the client, `S` from the server), canonical opcode name, frame length and the payload in hex. The trace is a full session capture, so it stays in the gitignored `data/` directory. Use it to see what the client received when a desktop report says something appeared, vanished or showed the wrong value.

## Passive NPCs for rendering checks

`TERA_DEBUG_PASSIVE_NPCS` lists NPC templates as `zone:template` pairs separated by commas, for example `828:5000`. Listed NPCs never acquire a target by perception, so they stay idle until attacked. The chat command `!passive 828:5000` toggles a template at run time, which also works when the launcher was started before the variable was set: a running launcher passes its own, older environment to every server it starts. Use it with the packet trace to separate spawn problems from combat problems: an NPC that vanishes while idle points at its spawn data, one that vanishes only when it engages points at the combat packets.
