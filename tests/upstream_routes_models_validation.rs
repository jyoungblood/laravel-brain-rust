use laravel_brain::{graph::Scan, scan};
use std::fs;
fn project(body: &str) -> tempfile::TempDir {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(p.path().join("Cargo.toml"),"[package]\nname='validation-parity'\nversion='0.1.0'\n[dependencies]\nlaravel-rust='=0.2.0'\n").unwrap();
    fs::write(p.path().join("src/lib.rs"), body).unwrap();
    p
}
fn run(body: &str) -> Scan {
    scan(project(body).path()).unwrap()
}
fn request(s: &Scan) -> &serde_json::Value {
    &s.graph
        .nodes
        .iter()
        .find(|n| n.id == "type::crate::RequestInput")
        .unwrap()
        .data
}
// Upstream: ValidationRulesExtractorTest.php | detects a concrete rules() method
// Upstream: ValidationRulesExtractorTest.php | extracts validation rows from rules() return arrays
// Port: Rust's explicit ValidatesRequest::rules hook adds fields through the typed Rules builder.
#[test]
fn concrete_native_rules_hook_lists_field_rules() {
    let s = run(
        r#"#[laravel::input]struct RequestInput{name:String,email:String}impl laravel::validation::ValidatesRequest for RequestInput{async fn authorize(_: &laravel::http::Request)->laravel::Result<bool>{Ok(true)}async fn rules(&self,request:&laravel::http::Request,rules:laravel::validation::Rules)->laravel::Result<laravel::validation::Rules>{Ok(rules.field("name",[Rule::required(),Rule::max_length(255)]).field("email",[Rule::required(),Rule::email()]))}}"#,
    );
    let d = request(&s);
    assert_eq!(d["hasValidationRules"], true);
    let rows = d["validationRules"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["field"], "name");
    assert_eq!(rows[1]["field"], "email");
    assert!(rows[0]["rules"].as_str().unwrap().contains("max_length"));
    assert!(rows[1]["rules"].as_str().unwrap().contains("email"));
}
// Upstream: ValidationRulesExtractorTest.php | separates a rules() it cannot read from no rules() at all
// Upstream: ValidationRulesExtractorTest.php | does not mistake an abstract rules() for one it can read
// Port: A concrete ValidatesRequest::rules hook may be opaque; a trait declaration alone cannot supply a concrete request rule body.
#[test]
fn opaque_rules_are_distinct_from_absent_or_abstract_rules() {
    let opaque = run(
        "#[laravel::input]struct RequestInput{name:String}impl laravel::validation::ValidatesRequest for RequestInput{async fn rules(&self,request:&laravel::http::Request,rules:laravel::validation::Rules)->laravel::Result<laravel::validation::Rules>{load_rules(request).await}} ",
    );
    assert_eq!(request(&opaque)["hasValidationRules"], true);
    assert_eq!(request(&opaque)["validationRules"], serde_json::json!([]));
    let absent =
        run("#[laravel::input]struct RequestInput{name:String}trait AbstractRules{fn rules();}");
    assert_eq!(request(&absent)["hasValidationRules"], false);
    assert_eq!(request(&absent)["validationRules"], serde_json::json!([]));
}
// Upstream: ValidationRulesExtractorTest.php | answers again once the file has changed
// Upstream: ValidationRulesExtractorTest.php | does not remember a file that is still being written
#[test]
fn validation_rows_refresh_even_when_size_and_timestamp_do_not_change() {
    let first = "#[laravel::input]struct RequestInput{#[validate(max_length(100))]name:String}";
    let second = first.replace("100", "200");
    let p = project(first);
    let file = p.path().join("src/lib.rs");
    let time = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    let pin = || {
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(time))
            .unwrap()
    };
    pin();
    let a = scan(p.path()).unwrap();
    fs::write(&file, second).unwrap();
    pin();
    let b = scan(p.path()).unwrap();
    assert!(
        request(&a)["validationRules"][0]["rules"]
            .as_str()
            .unwrap()
            .contains("100")
    );
    assert!(
        request(&b)["validationRules"][0]["rules"]
            .as_str()
            .unwrap()
            .contains("200")
    );
}
// Upstream: ValidationRulesExtractorTest.php | says no rather than throwing when the source does not parse
// Port: Whole-project scanning reports a structured Result error instead of PHP helper false/[]; empty source yields no invented rules.
#[test]
fn malformed_validation_source_is_an_error_without_panicking() {
    let p = project("#[laravel::input]struct Broken {");
    assert!(scan(p.path()).is_err());
    let s = run("");
    assert!(
        !s.graph
            .nodes
            .iter()
            .any(|n| n.data["validationRules"].is_array())
    );
}
#[test]
fn unrelated_field_methods_inside_rules_hook_do_not_invent_validation_rows() {
    let s = run(
        "#[laravel::input]struct RequestInput{name:String}impl laravel::validation::ValidatesRequest for RequestInput{async fn rules(&self,request:&laravel::http::Request,rules:laravel::validation::Rules)->laravel::Result<laravel::validation::Rules>{other.field(\"not_a_rule\",payload);Ok(rules)}}",
    );
    assert_eq!(request(&s)["hasValidationRules"], true);
    assert_eq!(request(&s)["validationRules"], serde_json::json!([]));
}
