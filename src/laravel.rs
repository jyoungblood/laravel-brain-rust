//! Optional native Laravel Rust service provider. Register only in local development.
use crate::{Result, api::BrainState};
use laravel::{
    container::Registrar,
    foundation::ServiceProvider,
    http::{Request, Response},
};
use std::path::Path;
/// Laravel Rust integration for a development application.
/// Release builds register no viewer routes, even if this provider is installed.
#[derive(Clone)]
pub struct BrainServiceProvider {
    state: BrainState,
}
impl BrainServiceProvider {
    /// Configure the browser-facing scheme when the development app uses HTTPS.
    pub fn with_https(mut self) -> Self {
        self.state.scheme = "https".into();
        self
    }
    /// Source root and snapshot are explicit; no environment or database credentials are read.
    pub fn new(
        project: impl AsRef<Path>,
        snapshot: impl AsRef<Path>,
        authority: impl Into<String>,
    ) -> Result<Self> {
        let project = project.as_ref().canonicalize()?;
        let snapshot = snapshot.as_ref().to_owned();
        let scan = crate::store::rescan(&project, &snapshot)?;
        Ok(Self {
            state: BrainState::new(project, snapshot, scan, authority.into()),
        })
    }
}
impl ServiceProvider for BrainServiceProvider {
    fn register(&self, app: &mut Registrar) {
        // Source inspection must not become an accidental production endpoint.
        if !cfg!(debug_assertions) {
            return;
        }
        let state = self.state.clone();
        app.routing().routes(move |route| {
            let root = state.clone();
            route.any("/_laravel-brain", move |request: Request| {
                let state = root.clone();
                async move {
                    Response::from_http(
                        crate::api::handle(axum::extract::State(state), request.into_http()).await,
                    )
                }
            });
            let nested = state.clone();
            route.any("/_laravel-brain/{*path}", move |request: Request| {
                let state = nested.clone();
                async move {
                    Response::from_http(
                        crate::api::handle(axum::extract::State(state), request.into_http()).await,
                    )
                }
            });
        });
    }
}
