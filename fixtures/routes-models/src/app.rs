pub fn configure() -> laravel::foundation::ApplicationBuilder {
    laravel::Application::configure().with_routing(|routing, _| {
        routing.routes(crate::routes::routes);
    })
}
