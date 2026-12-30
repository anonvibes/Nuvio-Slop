//! Port of PlexModels.kt (+ wire types live in plex_provider.rs once ported).

#[derive(Clone, Debug, PartialEq)]
pub struct PlexPin {
    pub id: i64,
    pub code: String,
    pub expires_at_ms: i64,
    pub strong: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlexPinStatus {
    Waiting,
    Expired,
    Linked { account_token: String },
}

#[derive(Clone, PartialEq)]
pub struct PlexAccount {
    pub token: String,
    pub id: String,
    pub uuid: String,
    pub name: String,
}

impl std::fmt::Debug for PlexAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PlexAccount(id={})", self.id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlexReach {
    Local,
    Remote,
    Relay,
    Offline,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlexAddress {
    pub uri: String,
    pub local: bool,
    pub relay: bool,
}

#[derive(Clone, PartialEq)]
pub struct PlexServer {
    pub machine_id: String,
    pub name: String,
    pub owned: bool,
    pub access_token: String,
    pub addresses: Vec<PlexAddress>,
    pub reach: PlexReach,
    pub address: Option<String>,
}

impl PlexServer {
    pub fn reached(&self, reach: PlexReach, address: Option<String>) -> PlexServer {
        PlexServer { reach, address, ..self.clone() }
    }
}

impl std::fmt::Debug for PlexServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PlexServer(machineId={}, reach={:?})", self.machine_id, self.reach)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlexHomeUser {
    pub id: String,
    pub uuid: String,
    pub name: String,
    pub has_pin: bool,
    pub admin: bool,
    pub restricted: bool,
}
