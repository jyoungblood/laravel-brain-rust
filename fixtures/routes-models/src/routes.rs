use crate::http::handlers::{posts, users};
use laravel::auth::Authenticate;
use laravel::prelude::*;
use laravel::routing::resource;

pub fn routes(route: &mut Router) {
    route.get("/ping", async || "pong");
    route.prefix("/v1").middleware(Authenticate).group(|route| {
        route.get("/users/{user}", users::show);
        route.prefix("/admin").group(|route| {
            route.get("/status", users::status);
        });
        resource!(posts);
    });
    #[cfg(feature = "experimental")]
    route.get("/experimental", users::status);
}
