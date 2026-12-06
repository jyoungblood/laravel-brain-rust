mod common;
#[test]
fn real_laravel_provider_registrations_bindings_and_injections_are_connected() {
    let scan = laravel_brain::scan(&common::fixture("lifecycle")).unwrap();
    let provider = common::node(&scan, "type::crate::container_demo::Package");
    assert_eq!(provider.kind, "service_provider");
    let bindings = provider.data["bindings"]
        .as_array()
        .expect("provider binding facts");
    assert!(
        bindings
            .iter()
            .any(|b| b["abstract"] == "crate::container_demo::Reports"
                && b["concrete"] == "crate::container_demo::Report"
                && b["lifetime"] == "singleton")
    );
    assert!(
        bindings
            .iter()
            .any(|b| b["abstract"] == "crate::container_demo::Settings"
                && b["lifetime"] == "instance")
    );
    for (source, target, kind) in [
        (
            "fn::crate::container_demo::register",
            "type::crate::container_demo::Package",
            "registers-provider",
        ),
        (
            "type::crate::container_demo::Reports",
            "type::crate::container_demo::Report",
            "container-binding",
        ),
        (
            "fn::crate::container_demo::show",
            "type::crate::container_demo::Reports",
            "container-injection",
        ),
        (
            "fn::crate::container_demo::Package::boot",
            "type::crate::container_demo::Reports",
            "container-resolves",
        ),
    ] {
        assert!(
            scan.graph
                .edges
                .iter()
                .any(|e| e.source == source && e.target == target && e.kind == kind),
            "missing {kind}"
        );
    }
}

#[test]
fn derived_mail_delivery_keeps_template_recipient_and_attachment_facts() {
    let scan = laravel_brain::scan(&common::fixture("lifecycle")).unwrap();
    let mail = common::node(&scan, "type::crate::delivery_demo::Receipt");
    assert_eq!(mail.kind, "mail");
    assert_eq!(mail.data["mail"]["view"], "mail.receipt");
    assert_eq!(mail.data["mail"]["attachments"][0]["field"], "invoice");
    assert_eq!(mail.data["mail"]["recipients"][0]["role"], "to");
    assert_eq!(mail.data["mail"]["dynamic"][0], "subject");
    assert!(common::edge(
        &scan,
        &mail.id,
        "view::template::mail.receipt"
    ));
    assert!(
        scan.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::delivery_demo::deliver"
                && e.target == mail.id
                && e.kind == "delivers")
    );
}
