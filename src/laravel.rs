//! Optional native Laravel Rust service provider. Register only in local development.
use crate::{Result, api::BrainState};
use std::path::Path;
/// Laravel Rust integration for a development application.
/// Native integration is rejected when debug assertions are disabled.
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

// Each minor has a distinct ServiceProvider trait. Only compile the adapters
// selected by the application, even if a workspace enables multiple versions.
macro_rules! provider {
    ($framework:ident) => {
        impl $framework::foundation::ServiceProvider for BrainServiceProvider {
            fn register(&self, app: &mut $framework::container::Registrar) {
                use $framework::http::{Request, Response};
                let state = self.state.clone();
                app.routing().routes(move |route| {
                    for path in ["/_laravel-brain", "/_laravel-brain/{*path}"] {
                        let state = state.clone();
                        route.any(path, move |request: Request| {
                            let state = state.clone();
                            async move {
                                Response::from_http(
                                    crate::api::handle(
                                        axum::extract::State(state),
                                        request.into_http(),
                                    )
                                    .await,
                                )
                            }
                        });
                    }
                });
            }
        }
    };
}

#[cfg(feature = "laravel")]
provider!(laravel);
#[cfg(feature = "laravel-0-3")]
provider!(laravel03);
#[cfg(feature = "laravel-0-4")]
provider!(laravel04);
