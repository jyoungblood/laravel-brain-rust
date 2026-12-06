# Supported source analysis

The supported behavior and limits are described in [RUST-RELIABILITY.md](RUST-RELIABILITY.md), with current test results in [VERIFICATION.md](VERIFICATION.md).

## Supported analysis

The scanner reads syntax only. No target build, build script, proc-macro executable, application request or database query is needed.

- Common macro argument expressions: serde_json JSON (nested objects/arrays), Laravel props/view data, model writes, SQL queries/raw expressions/values, std formatting/vector/assertion/matches macros and tracing fields.
- Single-arm macro_rules forwarding with comma-separated expr/path/ident captures. Expansion is bounded at 16 nested calls. Repetition, token munching, hygiene-dependent cross-scope expansion and generated declarations are not a compiler expansion service.
- Local function pointers, callback edges and inline closure bodies. A pointer changed differently across branches is unresolved rather than falsely selecting the last assignment.
- Scoped imports, local glob candidates, simple type aliases and a pinned Laravel 0.2 prelude export adapter. Conflicting glob/trait methods remain ambiguous. Custom literal module paths stay inside the selected source root.
- Trait-object and simple trait-bound calls show `possible-call` edges to known source implementations. These are candidates; external implementations and runtime container decisions can differ.
- Up to 16 literal view names from if/match expressions and local bindings are retained as possible render targets.

## Security rules

PUBLIC_WRITE and MISSING_THROTTLE use exact recognized middleware identities, constructor chains, removal modifiers, authenticated extractors and unconditionally checked Laravel rate limits with both nested Result layers propagated (`await??`) before visible effects. They do not infer protection from an arbitrary identifier containing “auth”. Handler/deployment controls can still require review.

MASS_ASSIGNMENT, UNVALIDATED_INPUT, XSS_DIRECT_OUTPUT, XSS_HTML_DECODE and SQL_INJECTION track recognized request input through locals, branches, helper arguments/returns, closures and model instance writes. Validated/explicitly selected fields are distinguished from bulk input; validation does not imply HTML escaping. Parameter values bound separately from SQL text are not reported as SQL-text injection. Findings include source file, line, confidence and evidence. Route summaries and MCP route-security results retain reachable helper findings and the highest severity. Stable finding IDs prevent double-counting; database catalogue application refreshes tab counts.

XSS_TEMPLATE_UNESCAPED identifies explicit `safe` output in linked HTML templates. Comments and ordinary escaped interpolation are excluded. This is a medium-severity syntax review point; it is not a claim that trusted rich text is exploitable. JavaScript/JSX taint and component graphs are not analyzed by this rule.

Dataflow is bounded to 12 nested function calls and 10,000 expressions per entry analysis. Recursion/limit diagnostics are retained. Dynamic calls, complex receiver inference, unknown sanitizers, heap aliasing and feature-conditional code are not proofs of safety. Shared helper findings are conservative across callers. No external vulnerability scanner is run. A clean report is not an audit certificate.

OPEN_REDIRECT and SSRF also track recognized request input into redirect and outbound HTTP destinations. HTML escaping only clears HTML-context taint; it does not sanitize SQL or URL contexts. Literal Jinja dependencies are followed recursively with confinement and cycle limits. Optional external reports supplement these ten source rules; their coverage and freshness are independent of this scanner.

## Explicit project conventions

Optional Cargo configuration (exact strings or `*` globs):

```toml
[package.metadata.laravel-brain.security]
auth-middleware = ["crate::middleware::require_user"]
admin-middleware = ["crate::middleware::require_admin"]
throttle-middleware = ["crate::middleware::login_limit"]
trusted-write-uris = ["/webhooks/provider"]
```

Only PUBLIC_WRITE is exempted by trusted-write-uris. These declarations do not suppress dataflow or template findings. Patterns are explicit project assertions, not automatically inferred trust.

## Regression discipline for later ports

`tests/hardening.rs` contains positive and negative source fixtures. They are parser fixtures; some deliberately use unresolved symbols and must never need compilation. Keep the separately compilable lifecycle and route/model fixtures as framework integration gates. Start new analysis patterns with a failing fixture, preserve source evidence, and test both unsafe and safe cases. Repeat installed-package and original-viewer contract checks after native analyzer changes.
