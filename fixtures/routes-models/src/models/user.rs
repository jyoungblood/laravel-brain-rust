use super::{Comment, Post};
use laravel::model::{BelongsToMany, HasMany, HasOne, model};

#[model(table = "people")]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[has_many(foreign_key = "author_email", local_key = "email")]
    pub posts: HasMany<Post>,
    #[has_one]
    pub featured_comment: HasOne<Option<Comment>>,
    #[belongs_to_many(table = "bookmarks")]
    pub bookmarks: BelongsToMany<Post>,
}
