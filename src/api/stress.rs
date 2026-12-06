//! Bounded HTTP runs against an explicitly selected loopback target.
use crate::Result;
use reqwest::{Client, Method, Url, header::HeaderMap};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Config {
    method: String,
    url: String,
    count: usize,
    concurrency: usize,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default = "default_timeout")]
    timeout: f64,
}

fn default_timeout() -> f64 {
    10.0
}

pub(super) struct Prepared {
    client: Client,
    method: Method,
    url: Url,
    headers: HeaderMap,
    body: String,
    count: usize,
    concurrency: usize,
}

/// Resolve once and pin the validated addresses for the entire run. Parsing URL
/// hosts as IP addresses also avoids passing bracketed IPv6 literals to DNS.
async fn loopback_addresses(url: &Url) -> Result<Vec<SocketAddr>> {
    let port = url.port_or_known_default().ok_or("Missing port")?;
    let host = url.host_str().ok_or("Missing host")?;
    let addresses = if let Ok(ip) = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
    {
        vec![SocketAddr::new(ip, port)]
    } else {
        if host != "localhost" && !host.ends_with(".test") && !host.ends_with(".local") {
            return Err("Stress target must be localhost, a loopback IP, *.test or *.local".into());
        }
        tokio::net::lookup_host((host, port)).await?.collect()
    };
    if addresses.is_empty() || addresses.iter().any(|address| !address.ip().is_loopback()) {
        return Err("Stress target must resolve only to loopback addresses".into());
    }
    Ok(addresses)
}

impl Config {
    pub(super) async fn prepare(self) -> Result<Prepared> {
        if !(1..=200).contains(&self.count)
            || !(1..=20).contains(&self.concurrency)
            || !self.timeout.is_finite()
            || !(1.0..=30.0).contains(&self.timeout)
        {
            return Err(
                "Stress limits: count 1–200, concurrency 1–20, timeout 1–30 seconds".into(),
            );
        }
        if ![
            "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "QUERY",
        ]
        .contains(&self.method.as_str())
        {
            return Err("Unsupported HTTP method".into());
        }
        let method = Method::from_bytes(self.method.as_bytes())?;
        let url = Url::parse(&self.url)?;
        if !["http", "https"].contains(&url.scheme())
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("Only local HTTP(S) URLs are allowed".into());
        }
        let addresses = loopback_addresses(&url).await?;
        let host = url.host_str().ok_or("Missing host")?;
        let mut headers = HeaderMap::new();
        for (name, value) in self.headers {
            headers.insert(
                reqwest::header::HeaderName::from_bytes(name.as_bytes())?,
                value.parse()?,
            );
        }
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .resolve_to_addrs(host, &addresses)
            .timeout(Duration::from_secs_f64(self.timeout))
            .build()?;
        Ok(Prepared {
            client,
            method,
            url,
            headers,
            body: self.body.unwrap_or_default(),
            count: self.count,
            concurrency: self.concurrency,
        })
    }
}

impl Prepared {
    pub(super) async fn run(self) -> Result<Value> {
        let start = Instant::now();
        let semaphore = Arc::new(Semaphore::new(self.concurrency));
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..self.count {
            let semaphore = semaphore.clone();
            let request = self
                .client
                .request(self.method.clone(), self.url.clone())
                .headers(self.headers.clone())
                .body(self.body.clone());
            tasks.spawn(async move {
                let _permit = semaphore.acquire_owned().await?;
                let start = Instant::now();
                let result = async {
                    let mut response = request.send().await?;
                    let status = response.status().as_u16();
                    // Count completion time without retaining potentially large bodies.
                    while response.chunk().await?.is_some() {}
                    Ok::<_, reqwest::Error>(status)
                }
                .await
                .map_err(|error| error.to_string());
                Ok::<_, tokio::sync::AcquireError>((start.elapsed().as_secs_f64() * 1000.0, result))
            });
        }
        let mut times = Vec::with_capacity(self.count);
        let mut statuses: BTreeMap<String, usize> = BTreeMap::new();
        let mut errors = vec![];
        let mut succeeded = 0;
        while let Some(result) = tasks.join_next().await {
            let (time, result) = result??;
            times.push(time);
            match result {
                Ok(status) => {
                    *statuses.entry(status.to_string()).or_default() += 1;
                    if (200..400).contains(&status) {
                        succeeded += 1;
                    }
                }
                Err(error) => errors.push(error),
            }
        }
        times.sort_by(f64::total_cmp);
        let percentile = |p: f64| {
            times[((times.len() as f64 * p).ceil() as usize)
                .saturating_sub(1)
                .min(times.len() - 1)]
        };
        let wall = start.elapsed().as_secs_f64();
        Ok(json!({
            "total": self.count, "succeeded": succeeded, "failed": self.count - succeeded,
            "successRate": succeeded as f64 / self.count as f64 * 100.0,
            "errorRate": (self.count - succeeded) as f64 / self.count as f64 * 100.0,
            "throughput": self.count as f64 / wall,
            "timing": {"min": times[0], "max": times.last(), "avg": times.iter().sum::<f64>() / times.len() as f64, "p50": percentile(0.5), "p95": percentile(0.95), "p99": percentile(0.99)},
            "statusDistribution": statuses, "errors": errors, "wallTimeMs": wall * 1000.0
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ipv4_and_ipv6_loopback_literals_resolve_without_dns() {
        for (url, expected) in [
            ("http://127.0.0.1:8123", "127.0.0.1:8123"),
            ("http://[::1]:8123", "[::1]:8123"),
        ] {
            assert_eq!(
                loopback_addresses(&Url::parse(url).unwrap()).await.unwrap(),
                vec![expected.parse::<SocketAddr>().unwrap()]
            );
        }
        for url in [
            "http://192.168.1.1",
            "http://[2001:db8::1]",
            "https://example.com",
        ] {
            assert!(loopback_addresses(&Url::parse(url).unwrap()).await.is_err());
        }
    }
}
