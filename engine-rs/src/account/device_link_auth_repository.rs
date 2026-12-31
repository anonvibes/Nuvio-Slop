//! Port of core/auth/DeviceLinkAuthRepository.kt and DeviceSessionRegistration(.desktop).kt.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::app::App;
use crate::core::log::line;
use crate::core::{Core, Session, StateFlow};

use super::AuthState;

const MAX_CONSECUTIVE_POLL_FAILURES: u32 = 3;
const MAX_POLL_ATTEMPTS: u32 = 120;
const OFFICIAL_LINK_URL: &str = "https://nuvio.tv/link";
const START_FAILED: &str = "Start";
const COMPLETE_FAILED: &str = "Complete";
const REGISTRATION_INTERVAL: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug, PartialEq, Default)]
pub enum DeviceLinkAuthState {
    #[default]
    Idle,
    Starting,
    AwaitingApproval { code: String, web_url: String, expires_at_millis: i64 },
    Approved,
    Expired,
    Error { message: String },
}

pub struct DeviceLinkAuthRepository {
    core: Arc<Core>,
    pub state: StateFlow<DeviceLinkAuthState>,
    active_job: parking_lot::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

struct StartedSession {
    device_code: String,
    user_code: String,
    verification_url: String,
    poll_interval_seconds: u64,
}

impl DeviceLinkAuthRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, state: StateFlow::new(DeviceLinkAuthState::Idle), active_job: parking_lot::Mutex::new(None) }
    }

    pub async fn start(&self) {
        let mut job = self.active_job.lock();
        if matches!(
            self.state.value(),
            DeviceLinkAuthState::Starting | DeviceLinkAuthState::AwaitingApproval { .. }
        ) {
            return;
        }
        if let Some(old) = job.take() {
            old.abort();
        }
        self.state.set(DeviceLinkAuthState::Starting);
        let app = self.core.app();
        *job = Some(tokio::spawn(async move { app.account.device_link_auth_repository.run().await }));
    }

    pub fn cancel(&self) {
        if let Some(job) = self.active_job.lock().take() {
            job.abort();
        }
        self.state.set(DeviceLinkAuthState::Idle);
    }

    async fn run(&self) {
        let nonce = uuid::Uuid::new_v4().to_string();
        let Some(session) = self.start_session(&nonce).await else {
            line("DeviceLinkAuth", "Device link sign-in failed to start");
            self.state.set(DeviceLinkAuthState::Error { message: START_FAILED.into() });
            return;
        };
        let interval = session.poll_interval_seconds.clamp(2, 10);
        let expires_at_millis = crate::core::time::now_millis() + (interval * u64::from(MAX_POLL_ATTEMPTS)) as i64 * 1000;
        self.state.set(DeviceLinkAuthState::AwaitingApproval {
            code: format_device_link_code(&session.user_code),
            web_url: session.verification_url.clone(),
            expires_at_millis,
        });
        let next = self.poll_and_complete(&session, &nonce, Duration::from_secs(interval)).await;
        self.state.set(next);
    }

    async fn start_session(&self, nonce: &str) -> Option<StartedSession> {
        let configuration = self.core.server_configuration.active.value();
        let link_url = if configuration.is_custom {
            format!("{}/link", configuration.backend_url.trim_end_matches('/'))
        } else {
            OFFICIAL_LINK_URL.to_string()
        };
        let params = json!({
            "p_device_nonce": nonce,
            "p_redirect_base_url": link_url,
            "p_device_name": current_device_metadata().1,
            "p_device_type": "mobile",
        });
        let answer = self.core.supabase.rpc("start_device_login_session", params).await.ok()?;
        let row = answer.as_array()?.first()?;
        let text = |key: &str| row.get(key).and_then(Value::as_str).filter(|v| !v.trim().is_empty()).map(str::to_string);
        Some(StartedSession {
            device_code: text("device_code")?,
            user_code: text("user_code")?,
            verification_url: text("verification_uri_complete")?,
            poll_interval_seconds: row.get("poll_interval_seconds").and_then(Value::as_u64).unwrap_or(3),
        })
    }

    /// Returns the final state.
    async fn poll_and_complete(&self, session: &StartedSession, nonce: &str, interval: Duration) -> DeviceLinkAuthState {
        let failed = || DeviceLinkAuthState::Error { message: COMPLETE_FAILED.into() };
        let mut consecutive_failures = 0;
        for _ in 0..MAX_POLL_ATTEMPTS {
            tokio::time::sleep(interval).await;
            let params = json!({ "p_code": session.device_code, "p_device_nonce": nonce });
            let status = self.core.supabase.rpc("poll_tv_login_session", params).await.ok().and_then(|answer| {
                Some(answer.as_array()?.first()?.get("status")?.as_str()?.trim().to_lowercase())
            });
            let Some(status) = status else {
                consecutive_failures += 1;
                if consecutive_failures >= MAX_CONSECUTIVE_POLL_FAILURES {
                    // Kotlin reports a lost connection as a failed start.
                    return DeviceLinkAuthState::Error { message: START_FAILED.into() };
                }
                continue;
            };
            consecutive_failures = 0;
            match status.as_str() {
                "pending" => {}
                "approved" => {
                    self.state.set(DeviceLinkAuthState::Approved);
                    return match self.complete_session(&session.device_code, nonce).await {
                        Some(()) => DeviceLinkAuthState::Approved,
                        None => failed(),
                    };
                }
                _ => return DeviceLinkAuthState::Expired,
            }
        }
        DeviceLinkAuthState::Expired
    }

    async fn complete_session(&self, device_code: &str, nonce: &str) -> Option<()> {
        let payload = json!({ "code": device_code, "device_nonce": nonce });
        let answer = self.core.supabase.invoke_function("tv-logins-exchange", payload).await.ok()?;
        let access_token = answer.get("access_token")?.as_str()?.to_string();
        let refresh_token = answer.get("refresh_token")?.as_str()?.to_string();
        let expires_in = answer.get("expires_in").and_then(Value::as_i64).filter(|v| *v > 0)?;
        let token_type = answer
            .get("token_type")
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty())
            .unwrap_or("bearer");
        let mut map = Map::new();
        map.insert("access_token".into(), json!(access_token));
        map.insert("refresh_token".into(), json!(refresh_token));
        map.insert("expires_in".into(), json!(expires_in));
        map.insert("token_type".into(), json!(token_type));
        map.insert("type".into(), json!(""));
        map.insert(
            "expiresAt".into(),
            json!(crate::core::time::millis_to_iso(crate::core::time::now_millis() + expires_in * 1000)),
        );
        // The session is stored once, complete: one without a user would read as signed out.
        let user = match answer.get("user").filter(|u| !u.is_null()) {
            Some(user) => user.clone(),
            None => self.core.supabase.retrieve_user_with(&access_token).await.ok()?,
        };
        map.insert("user".into(), user);
        self.core.supabase.import_session(Session(map));
        Some(())
    }
}

/// Kotlin `formatDeviceLinkCode`.
fn format_device_link_code(value: &str) -> String {
    let normalized: Vec<char> = value.to_uppercase().chars().filter(|c| c.is_alphanumeric()).take(6).collect();
    if normalized.len() <= 3 {
        normalized.into_iter().collect()
    } else {
        let head: String = normalized[..3].iter().collect();
        let tail: String = normalized[3..].iter().collect();
        format!("{head}-{tail}")
    }
}

/// Kotlin `currentDeviceClientMetadata`: (client name, device name, platform).
fn current_device_metadata() -> (&'static str, String, String) {
    let (os_name, os_version) = os_name_and_version();
    let device_name = ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .map(|v| v.trim().to_string())
        .find(|v| !v.is_empty())
        .unwrap_or_else(|| format!("{os_name} device"));
    ("Nuvio Desktop", device_name, device_platform(&os_name, &os_version))
}

/// Kotlin joins `os.name` and `os.version`, leaving out whichever is blank.
fn device_platform(os_name: &str, os_version: &str) -> String {
    [os_name.trim(), os_version.trim()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Java's `os.name` and `os.version` on Windows.
#[cfg(any(windows, test))]
fn java_windows_os(major: u32, minor: u32, build: u32, workstation: bool) -> (String, String) {
    let name = match (major, minor) {
        (10, _) if workstation => if build >= 22000 { "Windows 11" } else { "Windows 10" },
        (10, _) => match build {
            26040.. => "Windows Server 2025",
            20348.. => "Windows Server 2022",
            17763.. => "Windows Server 2019",
            _ => "Windows Server 2016",
        },
        (6, 3) => "Windows 8.1",
        _ => "Windows",
    };
    (name.to_string(), format!("{major}.{minor}"))
}

#[cfg(windows)]
fn os_name_and_version() -> (String, String) {
    /// `OSVERSIONINFOEXW`.
    #[repr(C)]
    struct VersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform_id: u32,
        service_pack: [u16; 128],
        service_pack_major: u16,
        service_pack_minor: u16,
        suite_mask: u16,
        product_type: u8,
        reserved: u8,
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut VersionInfo) -> i32;
    }
    // SAFETY: an all-zero value is valid for this plain C struct.
    let mut info: VersionInfo = unsafe { std::mem::zeroed() };
    info.size = std::mem::size_of::<VersionInfo>() as u32;
    // SAFETY: `info` is writable and `size` says how large it is.
    if unsafe { RtlGetVersion(&mut info) } != 0 {
        return ("Windows".to_string(), String::new());
    }
    // VER_NT_WORKSTATION is 1.
    java_windows_os(info.major, info.minor, info.build, info.product_type == 1)
}

#[cfg(target_os = "macos")]
fn os_name_and_version() -> (String, String) {
    let version = std::process::Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .unwrap_or_default();
    ("Mac OS X".to_string(), version.trim().to_string())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn os_name_and_version() -> (String, String) {
    ("Desktop".to_string(), String::new())
}

/// Kotlin `buildDeviceRegistrationParams`; the last argument is (client name, device name, platform).
fn device_registration_params(
    installation_id: &str,
    client_version: &str,
    (client_name, device_name, platform): (&str, String, String),
) -> Value {
    json!({
        "p_installation_id": installation_id,
        "p_client_name": client_name,
        "p_client_version": client_version,
        "p_platform": platform,
        "p_device_name": device_name,
    })
}

pub struct DeviceSessionRegistration {
    core: Arc<Core>,
    last_registration: tokio::sync::Mutex<Option<Instant>>,
}

impl DeviceSessionRegistration {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, last_registration: tokio::sync::Mutex::new(None) }
    }

    pub async fn register_current_session(&self) {
        self.register_if_authenticated(false).await;
    }

    pub async fn register_if_authenticated(&self, force: bool) -> bool {
        let app: Arc<App> = self.core.app();
        match app.account.auth_repository.state.value() {
            AuthState::Authenticated { is_anonymous: false, .. } => {}
            _ => return false,
        }
        let mut last = self.last_registration.lock().await;
        if !force && last.is_some_and(|at| at.elapsed() < REGISTRATION_INTERVAL) {
            return true;
        }
        let params = device_registration_params(
            &app.account.sync_client_identity.current_client_id(),
            crate::core::config::VERSION_NAME,
            current_device_metadata(),
        );
        match self.core.supabase.rpc("register_current_device", params).await {
            Ok(_) => {
                *last = Some(Instant::now());
                true
            }
            Err(error) => {
                line("DeviceSessionRegistration", &format!("Device session registration failed: {error}"));
                false
            }
        }
    }
}

/// DeviceSessionRegistrationTest.kt: what the server is told about this computer.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeServer, Recorded};

    #[test]
    fn registration_params_carry_every_value_unchanged() {
        let params = device_registration_params(
            "nuvio-desktop-installation",
            "1.2.3",
            ("Nuvio Desktop", "Nayif MacBook Pro".to_string(), "macOS 15.5".to_string()),
        );
        assert_eq!(params["p_installation_id"], "nuvio-desktop-installation");
        assert_eq!(params["p_client_name"], "Nuvio Desktop");
        assert_eq!(params["p_client_version"], "1.2.3");
        assert_eq!(params["p_platform"], "macOS 15.5");
        assert_eq!(params["p_device_name"], "Nayif MacBook Pro");
    }

    #[tokio::test]
    async fn builds_official_client_registration_payload() {
        let server = FakeServer::start(|_: &Recorded| (200, Value::Null)).await;
        let app = App::new(Core::for_tests(Some(&server.url)));
        app.account.auth_repository.state.set(AuthState::Authenticated {
            user_id: "user-1".to_string(),
            email: Some("user@example.test".to_string()),
            is_anonymous: false,
            session_pending: false,
        });

        assert!(app.account.device_session_registration.register_if_authenticated(true).await);

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/rest/v1/rpc/register_current_device");
        let params = requests[0].json();
        assert_eq!(params["p_installation_id"], app.account.sync_client_identity.current_client_id().as_str());
        assert_eq!(params["p_client_name"], "Nuvio Desktop");
        assert_eq!(params["p_client_version"], crate::core::config::VERSION_NAME);
        let platform = params["p_platform"].as_str().expect("platform");
        let (os_name, os_version) = os_name_and_version();
        assert_eq!(platform, device_platform(&os_name, &os_version));
        if cfg!(windows) {
            assert!(platform.starts_with("Windows ") && platform.ends_with(".0"), "{platform}");
        }
        assert!(params["p_device_name"].as_str().is_some_and(|name| !name.trim().is_empty()));
    }
}

#[cfg(test)]
mod platform_tests {
    use super::*;

    #[test]
    fn platform_is_the_java_os_name_and_version() {
        assert_eq!(java_windows_os(10, 0, 26300, true), ("Windows 11".to_string(), "10.0".to_string()));
        assert_eq!(java_windows_os(10, 0, 19045, true).0, "Windows 10");
        assert_eq!(java_windows_os(10, 0, 20348, false).0, "Windows Server 2022");
        assert_eq!(device_platform("Mac OS X", "15.5"), "Mac OS X 15.5");
        assert_eq!(device_platform("Desktop", " "), "Desktop");
    }
}
