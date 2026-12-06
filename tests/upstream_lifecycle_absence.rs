mod upstream_lifecycle_support;
use upstream_lifecycle_support::*;
// Upstream: AiAnalyzerTest.php | reports detected=false for a project that never names laravel/ai
// Upstream: AiGraphTest.php | leaves the graph untouched for a project that does not use the SDK
// Upstream: AiGraphTest.php | builds no AI tab for a project without agents
// Upstream: FilamentAnalyzerTest.php | returns detected=false when Filament is not installed
// Port: Laravel Rust0.2 has neither optional PHP extension; scanning similarly named ordinary modules must not invent extension nodes/tabs.
#[test]
fn absent_extensions_do_not_invent_nodes_or_tabs() {
    let s = run(
        "pub mod ai{pub struct Agent;pub struct Tool;}pub mod filament{pub struct Panel;pub struct Resource;}",
    );
    assert!(
        !s.graph
            .nodes
            .iter()
            .any(|n| n.kind.starts_with("ai_") || n.kind.starts_with("filament_"))
    );
    assert!(
        !s.manifest["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["category"] == "AI" || t["category"] == "Filament")
    );
    assert!(
        s.graph
            .nodes
            .iter()
            .any(|n| n.id == "type::crate::ai::Agent")
    );
    assert!(
        s.graph
            .nodes
            .iter()
            .any(|n| n.id == "type::crate::filament::Panel")
    );
}
