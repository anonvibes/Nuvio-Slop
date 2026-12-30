use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SimklAnimeIdPreference { Imdb, Mal, Kitsu, Tvdb }
impl SimklAnimeIdPreference {
    pub fn name(&self) -> &'static str { match self { Self::Imdb => "IMDB", Self::Mal => "MAL", Self::Kitsu => "KITSU", Self::Tvdb => "TVDB" } }
    pub fn from_storage(_value: Option<&str>) -> SimklAnimeIdPreference { todo!() }
}
pub const DEFAULT_SIMKL_ANIME_ID_PREFERENCE: SimklAnimeIdPreference = SimklAnimeIdPreference::Imdb;
