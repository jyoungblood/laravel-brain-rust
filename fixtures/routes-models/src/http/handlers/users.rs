use crate::models::User as Account;

pub async fn show(user: Account) -> String {
    user.name
}
pub async fn status() -> &'static str {
    "ok"
}
