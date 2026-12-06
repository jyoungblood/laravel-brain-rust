use crate::models::Post;

pub async fn index() -> &'static str {
    "posts"
}
pub async fn show(post: Post) -> String {
    post.title
}
