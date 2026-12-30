//! Port of SiloModels.kt.

use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, PartialEq)]
pub struct SiloServer {
    pub address: String,
    pub server_id: String,
    pub name: String,
    pub password_sign_in: bool,
    pub code_sign_in: bool,
    pub cancels_codes: bool,
}

#[derive(Clone, PartialEq)]
pub struct SiloCode {
    pub device_code: String,
    pub user_code: String,
    pub link: String,
    pub link_with_code: String,
    pub expires_at_ms: i64,
    pub server_expires_at: Option<String>,
    pub poll_every_ms: i64,
}

impl SiloCode {
    pub fn shown_code(&self) -> String {
        let digits: String = self.user_code.chars().filter(char::is_ascii_digit).collect();
        if digits.len() == 8 {
            format!("{} {}", &digits[..4], &digits[4..])
        } else {
            self.user_code.clone()
        }
    }
}

impl std::fmt::Debug for SiloCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SiloCode(expiresAtMs={})", self.expires_at_ms)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SiloCodeStatus {
    Waiting { opened: bool, expires_at_ms: i64, poll_after_ms: i64 },
    Approved { tokens: SiloTokens },
    Ended { reason: SiloCodeEnd },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiloCodeEnd {
    Expired,
    Denied,
    Canceled,
    Used,
}

#[derive(Clone, PartialEq)]
pub struct SiloTokens {
    pub access: String,
    pub refresh: String,
    pub issued_at_ms: i64,
    pub access_expires_at_ms: i64,
    pub user_id: String,
    pub user_name: String,
    pub password_change_needed: bool,
}

impl std::fmt::Debug for SiloTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SiloTokens(userId={})", self.user_id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SiloProfile {
    pub id: String,
    pub name: String,
    pub has_pin: bool,
    pub is_child: bool,
    pub is_primary: bool,
}

/// What a Silo connection keeps as its token: the token pair and the chosen profile. `sign_in_id` names the sign-in,
/// so devices sharing it through the Nuvio account can tell it from a newer one; `synced_at_ms` is when it was last
/// uploaded.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct SiloCredential {
    #[serde(default)]
    pub access: String,
    pub refresh: String,
    #[serde(default)]
    pub issued_at_ms: i64,
    #[serde(default, rename = "expires_at_ms")]
    pub access_expires_at_ms: i64,
    pub profile_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_token: Option<String>,
    #[serde(default)]
    pub sign_in_id: String,
    #[serde(default)]
    pub synced_at_ms: i64,
}

/// Kotlin `coerceInputValues`: a null where a value belongs is the default.
fn nd<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

macro_rules! wire {
    ($($name:ident { $($(#[$meta:meta])* $field:ident : $kind:ty),* $(,)? })*) => {$(
        #[derive(Clone, Default, Deserialize)]
        #[serde(default)]
        pub(crate) struct $name { $($(#[$meta])* pub $field: $kind),* }
    )*};
}

wire! {
    SystemInfoWire { api_major: Option<i32> }
    IdentityWire { #[serde(deserialize_with = "nd")] server_id: String }
    BrandingWire { server_name: Option<String> }
    ProvidersWire { #[serde(deserialize_with = "nd")] items: Vec<ProviderWire>, #[serde(deserialize_with = "nd")] password_login: bool }
    ProviderWire { #[serde(deserialize_with = "nd")] mode: String }
    DeviceCapabilityWire { #[serde(deserialize_with = "nd")] state: String, #[serde(deserialize_with = "nd")] cancel: bool }
    DeviceStartWire {
        #[serde(deserialize_with = "nd")] device_code: String,
        #[serde(deserialize_with = "nd")] user_code: String,
        #[serde(deserialize_with = "nd")] verification_uri: String,
        #[serde(deserialize_with = "nd")] verification_uri_complete: String,
        expires_at: Option<String>,
        expires_in: Option<i64>,
        interval: Option<i64>,
    }
    DevicePollWire {
        #[serde(deserialize_with = "nd")] status: String,
        poll_after: Option<i64>,
        #[serde(deserialize_with = "nd")] opened: bool,
        expires_at: Option<String>,
        tokens: Option<TokenPairWire>,
    }
    TokenPairWire {
        #[serde(deserialize_with = "nd")] access_token: String,
        #[serde(deserialize_with = "nd")] refresh_token: String,
        #[serde(deserialize_with = "nd")] expires_in: i64,
        user: Option<SiloAccountWire>,
    }
    SiloAccountWire {
        #[serde(deserialize_with = "nd")] id: String,
        #[serde(deserialize_with = "nd")] username: String,
        #[serde(deserialize_with = "nd")] password_change_required: bool,
    }
    ProfilesWire { #[serde(deserialize_with = "nd")] items: Vec<ProfileWire> }
    ProfileWire {
        #[serde(deserialize_with = "nd")] id: String,
        #[serde(deserialize_with = "nd")] name: String,
        #[serde(deserialize_with = "nd")] has_pin: bool,
        #[serde(deserialize_with = "nd")] is_child: bool,
        #[serde(deserialize_with = "nd")] is_primary: bool,
    }
    SiloPinWire { #[serde(deserialize_with = "nd")] valid: bool, profile_token: Option<String> }
    UserLibrariesWire { #[serde(deserialize_with = "nd")] items: Vec<UserLibraryWire> }
    UserLibraryWire {
        #[serde(deserialize_with = "nd")] id: String,
        #[serde(deserialize_with = "nd")] name: String,
        #[serde(rename = "type", deserialize_with = "nd")] kind: String,
        #[serde(deserialize_with = "nd")] sort_order: i64,
    }
    CatalogPageWire {
        #[serde(deserialize_with = "nd")] items: Vec<CatalogItemWire>,
        page: Option<PageWire>,
        total: Option<i32>,
        #[serde(deserialize_with = "nd")] total_exact: bool,
        window_cursor: Option<String>,
    }
    PageWire { #[serde(deserialize_with = "nd")] has_more: bool, next_cursor: Option<String> }
    CatalogItemWire {
        #[serde(deserialize_with = "nd")] content_id: String,
        #[serde(rename = "type", deserialize_with = "nd")] kind: String,
        #[serde(deserialize_with = "nd")] title: String,
        year: Option<i32>,
        release_date: Option<String>,
        first_air_date: Option<String>,
        last_air_date: Option<String>,
        show_status: Option<String>,
        runtime: Option<i32>,
        duration_seconds: Option<f64>,
        overview: Option<String>,
        content_rating: Option<String>,
        rating_imdb: Option<f64>,
        poster_url: Option<String>,
        backdrop_url: Option<String>,
        logo_url: Option<String>,
        series_poster_url: Option<String>,
        series_backdrop_url: Option<String>,
        #[serde(deserialize_with = "nd")] genres: Vec<String>,
        #[serde(deserialize_with = "nd")] countries: Vec<String>,
        user_state: Option<UserStateWire>,
        user_data: Option<UserDataWire>,
        position_seconds: Option<f64>,
        progress_updated_at: Option<String>,
        item_source: Option<String>,
        series_id: Option<String>,
        series_title: Option<String>,
        season_number: Option<i32>,
        episode_number: Option<i32>,
        air_date: Option<String>,
        imdb_id: Option<String>,
        tmdb_id: Option<String>,
        tvdb_id: Option<String>,
        #[serde(deserialize_with = "nd")] cast: Vec<PersonWire>,
        #[serde(deserialize_with = "nd")] crew: Vec<PersonWire>,
    }
    UserStateWire { #[serde(deserialize_with = "nd")] played: bool }
    UserDataWire { #[serde(deserialize_with = "nd")] played: bool, position_seconds: Option<f64>, duration_seconds: Option<f64> }
    PersonWire {
        #[serde(deserialize_with = "nd")] name: String,
        character: Option<String>,
        job: Option<String>,
        photo_url: Option<String>,
    }
    SeasonsWire { #[serde(deserialize_with = "nd")] items: Vec<SeasonWire> }
    SeasonWire { #[serde(deserialize_with = "nd")] season_number: i32 }
    EpisodesWire { #[serde(deserialize_with = "nd")] items: Vec<EpisodeWire> }
    EpisodeWire {
        #[serde(deserialize_with = "nd")] content_id: String,
        #[serde(deserialize_with = "nd")] season_number: i32,
        #[serde(deserialize_with = "nd")] episode_number: i32,
        #[serde(deserialize_with = "nd")] title: String,
        runtime: Option<i32>,
        air_date: Option<String>,
        overview: Option<String>,
        still_url: Option<String>,
        user_data: Option<UserDataWire>,
    }
    HomeLayoutWire { #[serde(deserialize_with = "nd")] sections: Vec<HomeSectionWire> }
    HomeSectionWire {
        #[serde(deserialize_with = "nd")] id: String,
        #[serde(deserialize_with = "nd")] section_type: String,
        #[serde(deserialize_with = "nd")] items: Vec<CatalogItemWire>,
    }
}
