//! MetadataSettingsBridge.kt: methods metadataSettings.snapshot / set / setSectionEnabled / setTabGroup /
//! move / reset. (Registered in stage 2; the meta-screen settings repository belongs to area content.)
use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;

pub fn register(_app: &Arc<App>, _bridge: &Bridge) {}
