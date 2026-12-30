//! The one place every area hangs off. Cross-area calls go through these fields.

use std::sync::Arc;

use crate::bridge::Bridge;
use crate::core::Core;
use crate::{
    account, audiosync, content, debrid, home, library, metadata, native, player_runtime, player_settings, runtime,
    servers, social, streams, subsync_auto, subsync_load, tracking, watch,
};

pub struct App {
    pub core: Arc<Core>,
    pub account: account::Service,
    pub home: home::Service,
    pub content: content::Service,
    pub metadata: metadata::Service,
    pub tracking: tracking::Service,
    pub watch: watch::Service,
    pub library: library::Service,
    pub streams: streams::Service,
    pub debrid: debrid::Service,
    pub servers: servers::Service,
    pub social: social::Service,
    pub player_settings: player_settings::Service,
    pub player_runtime: player_runtime::Service,
    /// A library area with no bridge methods of its own (so no `register`); Arc because its API needs it.
    pub native: Arc<native::Service>,
    pub subsync_auto: subsync_auto::Service,
    pub subsync_load: subsync_load::Service,
    pub audiosync: audiosync::Service,
    pub runtime: runtime::Service,
}

// Every Service lives in an Arc<App> shared across tokio threads: fail the build if one is not Send + Sync.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<App>();
};

impl App {
    /// Builds every area. Must run inside a tokio runtime. Does not register bridge methods.
    pub fn new(core: Arc<Core>) -> Arc<Self> {
        let attach = core.clone();
        let app = Arc::new(Self {
            account: account::Service::new(core.clone()),
            home: home::Service::new(core.clone()),
            content: content::Service::new(core.clone()),
            metadata: metadata::Service::new(core.clone()),
            tracking: tracking::Service::new(core.clone()),
            watch: watch::Service::new(core.clone()),
            library: library::Service::new(core.clone()),
            streams: streams::Service::new(core.clone()),
            debrid: debrid::Service::new(core.clone()),
            servers: servers::Service::new(core.clone()),
            social: social::Service::new(core.clone()),
            player_settings: player_settings::Service::new(core.clone()),
            player_runtime: player_runtime::Service::new(core.clone()),
            native: Arc::new(native::Service::new(core.clone())),
            subsync_auto: subsync_auto::Service::new(core.clone()),
            subsync_load: subsync_load::Service::new(core.clone()),
            audiosync: audiosync::Service::new(core.clone()),
            runtime: runtime::Service::new(core.clone()),
            core,
        });
        attach.attach_app(Arc::downgrade(&app));
        app
    }

    /// The bridge all areas publish to (same object as `core.bridge`).
    pub fn bridge(&self) -> &Bridge {
        &self.core.bridge
    }

    /// Lets every area register its bridge methods, snapshots and observers. Call once.
    pub fn register_all(self: &Arc<Self>) {
        let bridge = self.core.bridge.clone();
        account::register(self, &bridge);
        home::register(self, &bridge);
        content::register(self, &bridge);
        metadata::register(self, &bridge);
        tracking::register(self, &bridge);
        watch::register(self, &bridge);
        library::register(self, &bridge);
        streams::register(self, &bridge);
        debrid::register(self, &bridge);
        servers::register(self, &bridge);
        social::register(self, &bridge);
        player_settings::register(self, &bridge);
        native::register(self, &bridge);
        player_runtime::register(self, &bridge);
        subsync_auto::register(self, &bridge);
        subsync_load::register(self, &bridge);
        audiosync::register(self, &bridge);
        runtime::register(self, &bridge);
    }
}
