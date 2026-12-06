use super::{Comment, User};
use laravel::model::{BelongsTo, HasMany, model};

#[model]
pub struct Post {
    pub id: i64,
    pub author_email: String,
    pub title: String,
    #[belongs_to(foreign_key = "author_email", owner_key = "email")]
    pub author: BelongsTo<User>,
    #[has_many]
    pub comments: HasMany<Comment>,
}
