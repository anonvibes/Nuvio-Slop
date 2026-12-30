//! Port of features/simkl (interfaces only). Stage 2 adds one file per remaining Kotlin file
//! (api client, PKCE/PIN auth, sync engine/storage, projections, mutations, ratings, scrobble, ...).
pub mod simkl_anime_id_preference;
pub mod simkl_anime_watched_fallback;
pub mod simkl_auth_models;
pub mod simkl_auth_repository;
pub mod simkl_platform;
pub mod simkl_sync_models;
pub mod simkl_sync_repository;

pub use simkl_anime_id_preference::*;
pub use simkl_anime_watched_fallback::*;
pub use simkl_auth_models::*;
pub use simkl_auth_repository::*;
pub use simkl_platform::*;
pub use simkl_sync_models::*;
pub use simkl_sync_repository::*;
