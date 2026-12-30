//! Port of SiloProvider.kt, SiloClient.kt, SiloMapper.kt, SiloPlayback.kt.

use std::sync::Arc;

use crate::core::Core;
use crate::servers::server_models::*;
use crate::servers::server_provider::ServerResult;

use super::silo_models::*;

pub const SILO_PROVIDER_ID: &str = "silo";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiloSignInProblem {
    NotSilo,
    TemporaryPassword,
    PasswordSignInOff,
    TooManyTries,
}

pub struct SiloProvider {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl SiloProvider {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub async fn find_server(&self, typed: &str) -> ServerResult<SiloServer> {
        todo!("{typed}")
    }

    pub async fn start_code(&self, server: &SiloServer) -> ServerResult<SiloCode> {
        todo!("{:?}", server)
    }

    pub async fn poll_code(&self, server: &SiloServer, code: &SiloCode) -> ServerResult<SiloCodeStatus> {
        todo!("{:?} {:?}", server, code)
    }

    pub async fn cancel_code(&self, server: &SiloServer, code: &SiloCode) {
        todo!("{:?} {:?}", server, code)
    }

    pub async fn password_sign_in(&self, server: &SiloServer, username: &str, password: &str) -> ServerResult<SiloTokens> {
        todo!("{:?} {username} {}", server, password.len())
    }

    pub async fn check_usable(&self, server: &SiloServer, tokens: &SiloTokens) -> ServerResult<()> {
        todo!("{:?} {:?}", server, tokens)
    }

    pub async fn profiles(&self, server: &SiloServer, tokens: &SiloTokens) -> ServerResult<Vec<SiloProfile>> {
        todo!("{:?} {:?}", server, tokens)
    }

    pub async fn verify_pin(&self, server: &SiloServer, tokens: &SiloTokens, profile: &SiloProfile, pin: &str) -> ServerResult<Option<String>> {
        todo!("{:?} {:?} {:?} {}", server, tokens, profile, pin.len())
    }

    /// Kotlin `signIn(server, tokens, profile, profileToken)`.
    pub fn sign_in_with(&self, server: &SiloServer, tokens: &SiloTokens, profile: Option<&SiloProfile>, profile_token: Option<&str>) -> ServerSignIn {
        todo!("{:?} {:?} {:?} {}", server, tokens, profile, profile_token.is_some())
    }

    pub async fn abandon(&self, server: &SiloServer, tokens: &SiloTokens) {
        todo!("{:?} {:?}", server, tokens)
    }

    pub fn library_kind(kind: &str) -> Option<ServerMediaKind> {
        todo!("{kind}")
    }

    pub fn sign_in_problem(error: &ServerException) -> Option<SiloSignInProblem> {
        todo!("{error}")
    }
}

#[async_trait::async_trait]
impl crate::servers::server_provider::ServerProvider for SiloProvider {
    fn id(&self) -> &str {
        SILO_PROVIDER_ID
    }
    fn display_name(&self) -> &str {
        "Silo"
    }
    fn capabilities(&self) -> &[crate::servers::server_provider::ServerCapability] {
        todo!()
    }
    fn minimum_version(&self) -> &str {
        todo!()
    }
    async fn libraries(&self, session: &ServerSession) -> ServerResult<Vec<ServerLibrary>> {
        todo!("{:?}", session)
    }
    async fn library_page(&self, session: &ServerSession, library: &ServerLibrary, start: i32, limit: i32) -> ServerResult<ServerPage<ServerTitle>> {
        todo!("{:?} {} {start} {limit}", session, library.id)
    }
    async fn details(&self, session: &ServerSession, item_id: &str) -> ServerResult<ServerItemDetails> {
        todo!("{:?} {item_id}", session)
    }
    async fn candidates(&self, session: &ServerSession, item_id: &str) -> ServerResult<Vec<ServerCandidate>> {
        todo!("{:?} {item_id}", session)
    }
    async fn prepare_playback(&self, session: &ServerSession, request: &ServerPlaybackRequest) -> ServerResult<ServerPlaybackSession> {
        todo!("{:?} {:?}", session, request)
    }
}
