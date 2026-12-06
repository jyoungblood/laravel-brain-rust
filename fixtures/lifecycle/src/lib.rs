//! Executable Laravel Rust fixture: do not send requests to its mutation routes during scanning.
pub mod models {
    use laravel::model::{model, HasMany, BelongsTo};
    #[model(table = "users")]
    pub struct User {
        pub id: i64,
        pub email: String,
        #[has_many(foreign_key = "user_id", local_key = "id")]
        pub posts: HasMany<Post>,
    }
    #[model(table = "posts")]
    pub struct Post {
        pub id: i64,
        pub user_id: i64,
        pub title: String,
        #[belongs_to(foreign_key = "user_id", owner_key = "id")]
        pub user: BelongsTo<User>,
    }
}
pub mod events {
    use laravel::event::Event;
    #[derive(Event)]
    #[event(broadcast(private = "orders.{order_id}"))]
    pub struct OrderPlaced { pub order_id: i64 }
    #[derive(Event)]
    pub struct ReceiptSent { pub order_id: i64 }
}
pub mod jobs {
    use laravel::queue::{job,Queueable};
    #[derive(Queueable)]
    pub struct SendReceipt { pub order_id: i64 }
    #[job(tries = 3, timeout = std::time::Duration::from_secs(30))]
    impl SendReceipt {
        pub async fn handle(self) -> laravel::Result<()> {
            crate::services::deliver(self.order_id).await
        }
    }
}
pub mod listeners {
    use laravel::event::{Event,listener};
    use crate::events::OrderPlaced;
    #[listener]
    pub async fn receipt(event: Event<OrderPlaced>) -> laravel::Result<()> {
        crate::jobs::SendReceipt {order_id:event.order_id}.dispatch().await?;
        Ok(())
    }
}
pub mod services {
    use crate::{models::User,events::ReceiptSent};
    use laravel::{cache,db};
    pub async fn load() -> laravel::Result<u64> {
        let users = User::query().get().await?;
        for user in &users { let _ = User::find(user.id).await?; }
        let _:Option<u64> = cache::get("orders:count").await?;
        let _ = db::query!("SELECT count(*) FROM posts").select_as::<i64>().await?;
        Ok(users.len() as u64)
    }
    pub async fn deliver(order_id:i64) -> laravel::Result<()> {
        ReceiptSent {order_id}.dispatch().await?;
        Ok(())
    }
    pub fn unused() -> bool { true }
    pub fn page() -> laravel::inertia::Page { laravel::inertia::render("orders/index", ()) }
}
pub mod http {
    pub mod handlers {
        use laravel::{prelude::*,db};
        pub fn routes(route:&mut Router) {
            route.prefix("/api").group(|route| {
                route.get("/orders", index);
                route.post("/orders", store);
                for path in ["/old-orders", "/archive"] { route.get(path,async || "legacy"); }
            });
            route.redirect("/legacy", "/api/orders");
            route.fallback(async || "missing");
        }
        pub async fn index() -> laravel::Result<String> { Ok(crate::services::load().await?.to_string()) }
        pub async fn store() -> laravel::Result<String> {
            db::transaction(async |_| {
                crate::events::OrderPlaced {order_id:1}.dispatch().await?;
                Ok(())
            }).await?;
            Ok("created".into())
        }
    }
}
pub mod console {
    use laravel::{console::{command,Console},schedule::{self,Schedule}};
    #[command("orders:report")]
    pub async fn report(console:&mut Console) -> laravel::Result<()> {
        console.info(crate::services::load().await?.to_string());
        Ok(())
    }
    #[schedule::tasks]
    fn schedule(schedule:&mut Schedule){schedule.command("orders:report").daily().without_overlapping();}
}
pub mod channels {
    use laravel::broadcast::Channels;
    pub fn routes(channel:&mut Channels){channel.private("orders.{id}",authorize);}
    pub async fn authorize() -> bool {false}
}

pub mod container_demo {
    use laravel::container::{Container, Inject, Registrar};
    use laravel::foundation::ServiceProvider;
    use std::sync::Arc;
    pub trait Reports: Send + Sync { fn title(&self) -> &'static str; }
    pub struct Report;
    impl Reports for Report { fn title(&self) -> &'static str { "report" } }
    pub struct Settings;
    // The name deliberately does not end in Provider: identify the implemented trait.
    pub struct Package;
    impl ServiceProvider for Package {
        fn register(&self, app: &mut Registrar) {
            app.singleton_as::<dyn Reports, _, _>(|_| async { Ok(Arc::new(Report) as Arc<dyn Reports>) });
            app.instance(Settings);
        }
        async fn boot(&self, app: &Container) -> laravel::Result<()> {
            let _ = app.resolve::<dyn Reports>().await?;
            Ok(())
        }
    }
    pub fn register() {
        let _ = laravel::Application::configure()
            .with_providers(|providers| { providers.add(Package); });
    }
    pub fn show(reports: Inject<dyn Reports>) -> &'static str { reports.title() }
}

pub mod delivery_demo {
    use laravel::mail::{Mailable,Attachment};
    #[derive(Mailable)]
    #[mail(view="mail.receipt",subject="Receipt for {name}")]
    pub struct Receipt {
        pub name:String,
        #[mail(to)] pub recipient:String,
        #[mail(attach)] pub invoice:Attachment,
    }
    pub async fn deliver(receipt:Receipt)->laravel::Result<()> {
        laravel::mail::send(receipt).await?;
        Ok(())
    }
}
