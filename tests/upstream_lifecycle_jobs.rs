mod upstream_lifecycle_support;
use serde_json::json;
use upstream_lifecycle_support::*;
fn jobs() -> laravel_brain::graph::Scan {
    run(
        r#"use laravel::queue::{job,Queueable};use std::time::Duration;fn runtime_deadline()->Duration{Duration::from_secs(std::env::var("RETRY_SECONDS").unwrap().parse().unwrap())}
#[derive(Queueable)]pub struct RetryingJob;#[job(tries=5,timeout=Duration::from_secs(120),backoff=[Duration::from_secs(60)],retry_for=runtime_deadline())]impl RetryingJob{pub async fn handle(self){}}
#[derive(Queueable)]pub struct PlainJob;#[job]impl PlainJob{pub async fn handle(self){}}
#[derive(Queueable)]pub struct GuardedJob;pub struct WithoutOverlapping;impl WithoutOverlapping{pub fn release_after(self,n:u32)->Self{self}}pub struct RateLimited;
#[job]impl GuardedJob{pub fn middleware(&self)->(WithoutOverlapping,RateLimited){(WithoutOverlapping.release_after(10),RateLimited)}pub async fn handle(self){}}
"#,
    )
}
// Upstream: JobAnalyzerTest.php | reads the retry envelope a job declares as properties
// Upstream: JobAnalyzerTest.php | reads a typed property, not only an untyped one
// Port: Rust declares typed retry/timeout options on #[job], not PHP public properties.
#[test]
fn retry_envelope() {
    let s = jobs();
    let j = &node(&s, "type::crate::RetryingJob").data["job"];
    assert_eq!(j["tries"], 5);
    assert_eq!(j["timeout"], 120);
}
// Upstream: JobAnalyzerTest.php | treats a true property as the flag it is
// Port: Laravel Rust queue::dispatch defers inside a transaction by default; no per-job PHP afterCommit property exists.
#[test]
fn queued_jobs_defer_by_native_default() {
    let s = jobs();
    assert_eq!(
        node(&s, "type::crate::RetryingJob").data["job"]["afterCommit"],
        true
    );
}
// Upstream: JobAnalyzerTest.php | takes the value from a method whose body is just a return
// Port: The Rust #[job] option is a typed source expression; a one-delay backoff is represented as an array.
#[test]
fn constant_backoff_is_readable() {
    let s = jobs();
    let j = &node(&s, "type::crate::RetryingJob").data["job"];
    assert_eq!(j["backoff"], json!([60]));
    assert!(!j["dynamic"].as_array().unwrap().contains(&json!("backoff")));
}
// Upstream: JobAnalyzerTest.php | reports a fact the class computes rather than inventing a number for it
// Port: Rust retry_for is the retry lifetime option corresponding to PHP retryUntil.
#[test]
fn computed_retry_duration_is_uncertain() {
    let s = jobs();
    let j = &node(&s, "type::crate::RetryingJob").data["job"];
    assert!(
        j["dynamic"]
            .as_array()
            .unwrap()
            .contains(&json!("retry_for"))
    );
    assert!(j["retry_for"].is_null());
}
// Upstream: JobAnalyzerTest.php | names the middleware class, not the chained configuration around it
// Upstream: JobAnalyzerTest.php | reads middleware declared as a class name without constructing it
#[test]
fn middleware_types_are_named_from_typed_return() {
    let s = jobs();
    let middleware = node(&s, "type::crate::GuardedJob").data["job"]["middleware"]
        .as_array()
        .unwrap();
    assert!(middleware.contains(&json!("crate::WithoutOverlapping")));
    assert!(middleware.contains(&json!("crate::RateLimited")));
    assert!(
        !middleware
            .iter()
            .any(|v| v.as_str().unwrap().contains("release_after"))
    );
}
// Upstream: JobAnalyzerTest.php | says nothing at all about a job that declares nothing
// Port: Preserve native queue semantics but emit no invented retry/timeout values for an unconfigured job.
#[test]
fn plain_job_has_no_invented_envelope() {
    let s = jobs();
    let j = &node(&s, "type::crate::PlainJob").data["job"];
    for key in ["tries", "timeout", "backoff", "retry_for"] {
        assert!(j[key].is_null());
    }
    assert!(j["dynamic"].as_array().unwrap().is_empty());
    assert!(j["middleware"].as_array().unwrap().is_empty());
}
