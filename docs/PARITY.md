# Rust behavior parity

Baseline: `laramint/laravel-brain@07df09a40269db5bdac7ec242141bb825eae4e51`.

**All applicable pinned original cases have Rust behavior coverage.** The [inventory](upstream-case-inventory.json) records **910 declarations / 941 reference runs: 674 covered, 236 reviewed exclusions, zero pending**. [VERIFICATION.md](VERIFICATION.md) is the current execution record. The [behavior map](upstream-behavior-map.json) links original assertions to Rust tests; multiple originals can share a test where its assertions cover both behaviors.

| Surface | Rust contract | Explicit boundary |
| --- | --- | --- |
| Viewer | Original UI with Rust adaptations; graph, inspector and layout checks | User confirmed PNG export/resizing; no universal pixel guarantee |
| Source graph | Selected Cargo target, declared modules and in-project path dependencies | Separate applications are not combined; runtime-only targets can be unknown |
| Routes/models/services | Native registrations, relationships, resources, injection and call resolution | PHP inheritance/facade magic has no direct Rust counterpart |
| Lifecycle | Events/listeners, observers, broadcasts, jobs, ordered groups, schedules and transactions | Source spans and possible targets do not prove runtime order/selection |
| Flow/views/effects | Queries, cache, HTTP, template dependencies, mail and notifications | Unknown macros, computed loaders and opaque builders retain uncertainty |
| Security | Source rules, route metadata and optional external findings | No findings is not a security clearance |
| Storage/watch | Atomic JSON, incremental reuse, invalidation and recovery | Optional database graph backend excluded by design |
| MCP/context/history | Tools and result contracts, stdio/stateless HTTP, context/rules and history | No stateful SSE; PHP runtime-only options are excluded |
| Database metadata | Optional catalogue inspection with SQLite/MySQL/PostgreSQL checks | Independent of graph storage; not a continuous runtime monitor |
| Native package | Embedded assets, Rust integration and compilable fixture coverage | Tested environments and current package results are listed in VERIFICATION.md |

PHP-only Blade/Livewire/Filament/AI SDK mechanisms and framework methods without Laravel Rust 0.2 equivalents are excluded individually with evidence. Native equivalents are tested rather than inventing unavailable APIs. These exclusions are not uncompleted applicable translations.

## Application comparison evidence

Earlier read-only Workhole comparisons exposed and fixed real collector bugs: lifecycle traversal following unrelated ERD edges, policy actor leakage, transaction leakage, missing builder relationships/accessors, lost local imports and duplicated middleware/owner cards. The 20 shared PHP/Rust model relationships matched after correction; four extra timeline models belong to the Rust app. Shared ERD inputs produced identical Dagre coordinates after normalizing IDs and ordering.

The two applications are not identical source programs. Rust's explicit `Authenticated<User>` and middleware lookup produce type dependencies; PHP's base controller produces inheritance nodes. The saved PHP graph did not expose its Inertia view where Rust did. These historical comparisons separate source/analyzer differences from rendering settings; they are not a claim about today's running Workhole instance.

## Completion gate

```sh
./scripts/verify.sh --full
```

The full gate checks the upstream case accounting and executes the maintained implementation checks. Running the original PHP suite additionally requires its pinned checkout and Composer dependencies; see VERIFICATION.md. `acceptance.json` keeps universal parity false because arbitrary runtime behavior and every environment are not provable from a finite test suite; it does not indicate pending applicable cases. The historical completion and final-review documents are superseded by VERIFICATION.md.
