//! Server: TCP listeners and Bonjour (mDNS) advertisement.
//!
//! Advertises Companion and a minimal AirPlay discovery endpoint. MRP is disabled.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[cfg(not(target_os = "macos"))]
use mdns_sd::{ServiceDaemon, ServiceInfo};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Mutex};
use tokio::task::{JoinHandle, JoinSet};
use tracing::{debug, info, warn};

use sha2::{Digest, Sha256};

use crate::delegate::{AtvDelegate, EventKind, TrackpadMode};
use crate::error::{Error, Result};
use crate::identity::{self, DeviceIdentity};
use crate::inspector::InspectorHub;
use crate::media::{MediaHub, MediaInfo};
use crate::registry::{ActiveConnectionTracker, DeviceRegistry};
use crate::session::{CompanionSession, DEVICE_MODEL};
use crate::FrameType;

pub const MRP_PORT: u16 = 49152;
pub const COMPANION_PORT: u16 = 49153;
pub const SOURCE_VERSION: &str = "715.2";
pub const DEFAULT_DEVICE_NAME: &str = "Mac Remote";

/// Query the local Mac's computer name via `scutil --get ComputerName`.
pub fn detect_mac_computer_name() -> Option<String> {
    let name = identity::detect_computer_name();
    if name == DEFAULT_DEVICE_NAME {
        None
    } else {
        Some(name)
    }
}

/// Default device name: uses local Mac computer name on macOS, otherwise "Mac Remote".
pub fn default_device_name() -> String {
    identity::detect_computer_name()
}

/// Server configuration.
#[derive(Clone)]
pub struct AtvConfig {
    /// Device name shown in Apple TV Remote.
    pub name: String,
    /// Four-digit pairing PIN (0-9999).
    pub pin: u32,
    /// LAN IPv4 address to advertise; auto-detected when None.
    pub ip: Option<Ipv4Addr>,
    /// Trackpad mode: touch drives pointer deltas instead of direction keys (legacy boolean).
    pub mouse_mode: bool,
    /// Operating mode: Direction, Mouse, or Idle (preview only).
    pub trackpad_mode: TrackpadMode,
    /// Port for Debug Web UI & Inspector (disabled by default, loopback only).
    pub ui_port: Option<u16>,
    /// An owner-controlled, app-private persistence path for the first enrolled controller.
    pub controller_store: Option<std::path::PathBuf>,
    /// Initial mouse speed multiplier (default 0.5).
    pub mouse_speed: f64,
    /// Hardware / MAC-like identifier (e.g. "84:2F:57:2E:6C:EE").
    pub device_id: Option<String>,
    /// Unique UUID (e.g. "F232C260-003A-5396-99D1-F8164BB03DF2").
    pub server_identifier: Option<String>,
    /// Persistent private key seed (32 bytes).
    pub private_key: Option<[u8; 32]>,
}

impl std::fmt::Debug for AtvConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AtvConfig")
            .field("name", &self.name)
            .field("ip", &self.ip)
            .field("trackpad_mode", &self.trackpad_mode)
            .field("ui_port", &self.ui_port)
            .finish_non_exhaustive()
    }
}

impl Default for AtvConfig {
    fn default() -> Self {
        let identity = DeviceIdentity::detect();
        let settings = crate::settings::UserSettings::load();
        let initial_mode = settings
            .trackpad_mode
            .as_deref()
            .and_then(TrackpadMode::from_str_opt)
            .unwrap_or_else(|| {
                if settings.mouse_mode.unwrap_or(false) {
                    TrackpadMode::Mouse
                } else {
                    TrackpadMode::Direction
                }
            });
        Self {
            name: identity.name,
            pin: rand::Rng::gen_range(&mut rand::rngs::OsRng, 1000..=9999),
            ip: None,
            mouse_mode: initial_mode.is_mouse(),
            trackpad_mode: initial_mode,
            ui_port: None,
            controller_store: None,
            mouse_speed: settings.mouse_speed,
            device_id: Some(identity.device_id),
            server_identifier: Some(identity.server_identifier),
            private_key: Some(identity.private_key),
        }
    }
}

/// A running Apple TV simulator. Drop or call `stop()` to shut down.
pub struct AtvServer {
    config: AtvConfig,
    identity: DeviceIdentity,
    ip: Ipv4Addr,
    mrp_port: u16,
    companion_port: u16,
    airplay_port: u16,
    ui_port: Option<u16>,
    inspector: Arc<InspectorHub>,
    media_hub: Arc<MediaHub>,
    mouse_mode: Arc<AtomicBool>,
    trackpad_mode: Arc<AtomicU8>,
    delegate: Arc<dyn AtvDelegate>,
    shutdown_tx: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
    #[cfg(target_os = "macos")]
    dns_sd_children: Vec<tokio::process::Child>,
    #[cfg(not(target_os = "macos"))]
    mdns: AdvertisedMdns,
}

// On drop or partial startup failure, withdraw exactly the services we
// successfully registered. A ServiceDaemon owns a background thread.
#[cfg(not(target_os = "macos"))]
struct AdvertisedMdns {
    daemon: ServiceDaemon,
    fullnames: Vec<String>,
}

#[cfg(not(target_os = "macos"))]
impl Drop for AdvertisedMdns {
    fn drop(&mut self) {
        for name in &self.fullnames {
            if let Err(e) = self.daemon.unregister(name) {
                warn!("mDNS unregister failed for {name}: {e}");
            }
        }
        if let Err(e) = self.daemon.shutdown() { warn!("mDNS shutdown failed: {e}"); }
    }
}

impl AtvServer {
    /// Start listeners and advertise the three Bonjour services.
    pub async fn start(config: AtvConfig, delegate: Arc<dyn AtvDelegate>) -> Result<Self> {
        let trackpad_mode = Arc::new(AtomicU8::new(config.trackpad_mode as u8));
        let mouse_mode = Arc::new(AtomicBool::new(config.trackpad_mode.is_mouse()));
        Self::start_with_trackpad_mode(config, delegate, trackpad_mode, mouse_mode).await
    }

    /// Start listeners with a shared atomic mouse_mode boolean for live mode switching (legacy helper).
    pub async fn start_with_mouse_mode(
        config: AtvConfig,
        delegate: Arc<dyn AtvDelegate>,
        mouse_mode: Arc<AtomicBool>,
    ) -> Result<Self> {
        let initial_u8 = if mouse_mode.load(Ordering::SeqCst) {
            TrackpadMode::Mouse as u8
        } else {
            config.trackpad_mode as u8
        };
        let trackpad_mode = Arc::new(AtomicU8::new(initial_u8));
        Self::start_with_trackpad_mode(config, delegate, trackpad_mode, mouse_mode).await
    }

    /// Start listeners with shared atomic mode trackers.
    pub async fn start_with_trackpad_mode(
        config: AtvConfig,
        delegate: Arc<dyn AtvDelegate>,
        trackpad_mode: Arc<AtomicU8>,
        mouse_mode: Arc<AtomicBool>,
    ) -> Result<Self> {
        if config.pin > 9999 {
            return Err(Error::Protocol("pin must be between 0000 and 9999".into()));
        }
        if config.controller_store.is_some() && config.private_key.is_none() {
            return Err(Error::Protocol("persistent controller trust requires a receiver identity key".into()));
        }
        let identity = DeviceIdentity::from_config(&config);
        let mut config = config;
        config.name = identity.name.clone();
        config.device_id = Some(identity.device_id.clone());
        config.server_identifier = Some(identity.server_identifier.clone());
        config.private_key = Some(identity.private_key);

        let ip = match config.ip {
            Some(ip) => ip,
            None => detect_local_ip()?,
        };

        let trust = crate::controller_trust::ControllerTrust::load(config.controller_store.clone())?;
        // Now Playing is disabled until MRP has its own authenticated trust boundary.
        // Do not open or advertise an idle MRP listener as a substitute.
        let mrp_port = 0;
        let (companion_listener, companion_port) =
            bind_with_fallback(COMPANION_PORT, "Companion").await?;
        // Port 7000 is normally occupied when macOS AirPlay Receiver is on;
        // we only need this endpoint for discovery, so let the OS choose.
        let airplay_listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        let airplay_port = airplay_listener.local_addr()?.port();

        let inspector = InspectorHub::new();

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let mut tasks = Vec::new();
        let media_hub = MediaHub::new();

        tasks.push(tokio::spawn(airplay_loop(
            airplay_listener,
            identity.clone(),
            shutdown_rx.clone(),
        )));
        tasks.push(tokio::spawn(companion_loop(
            companion_listener,
            identity.clone(),
            config.pin,
            trust,
            delegate.clone(),
            inspector.clone(),
            trackpad_mode.clone(),
            mouse_mode.clone(),
            shutdown_rx.clone(),
        )));

        let mut actual_ui_port = None;
        if let Some(ui_p) = config.ui_port {
            match TcpListener::bind((Ipv4Addr::LOCALHOST, ui_p)).await {
                Ok(ui_listener) => {
                    actual_ui_port = Some(ui_listener.local_addr()?.port());
                    tasks.push(tokio::spawn(ui_loop(
                        ui_listener,
                        inspector.clone(),
                        delegate.clone(),
                        media_hub.clone(),
                        trackpad_mode.clone(),
                        mouse_mode.clone(),
                        identity.name.clone(),
                        shutdown_rx.clone(),
                    )));
                }
                Err(e) => {
                    warn!("failed to bind Debug UI on port {ui_p}: {e}");
                }
            }
        }

        let rpha = identity.device_id.replace(':', "").to_uppercase();
        let _airplay_id = {
            let mut h = Sha256::new();
            h.update(b"airplay-identity:");
            h.update(identity.server_identifier.as_bytes());
            hex::encode(&h.finalize()[..8]).to_uppercase()
        };
        let rphn = {
            let mut h = Sha256::new();
            h.update(b"rpHN:");
            h.update(identity.server_identifier.as_bytes());
            hex::encode(&h.finalize()[..6]).to_uppercase()
        };
        let rpad = {
            let mut h = Sha256::new();
            h.update(b"rpAD:");
            h.update(identity.server_identifier.as_bytes());
            hex::encode(&h.finalize()[..6]).to_uppercase()
        };
        let rphi = {
            let mut h = Sha256::new();
            h.update(b"rpHI:");
            h.update(identity.server_identifier.as_bytes());
            hex::encode(&h.finalize()[..6]).to_uppercase()
        };
        let pk = {
            let mut h = Sha256::new();
            h.update(b"pk:");
            h.update(identity.server_identifier.as_bytes());
            hex::encode(&h.finalize()[..16])
        };

        let services: Vec<(&str, u16, Vec<(&str, &str)>)> = vec![
            (
                "_companion-link._tcp.local.",
                companion_port,
                vec![
                    ("rpMac", "1"),
                    ("rpHA", rpha.as_str()),
                    ("rpHN", rphn.as_str()),
                    ("rpVr", SOURCE_VERSION),
                    ("rpMd", DEVICE_MODEL),
                    ("rpFl", "0x36782"),
                    ("rpAD", rpad.as_str()),
                    ("rpHI", rphi.as_str()),
                    ("rpBA", identity.device_id.as_str()),
                    ("rpmrtid", identity.unique_id.as_str()),
                ],
            ),
            (
                "_airplay._tcp.local.",
                airplay_port,
                vec![
                    ("deviceid", identity.device_id.as_str()),
                    ("features", "0x5A7FFFF7,0x1E"),
                    ("flags", "0x44"),
                    ("model", DEVICE_MODEL),
                    ("srcvers", SOURCE_VERSION),
                    ("vv", "2"),
                    ("pi", identity.server_identifier.as_str()),
                    ("pk", pk.as_str()),
                    ("name", identity.name.as_str()),
                ],
            ),
        ];

        #[cfg(target_os = "macos")]
        let mut dns_sd_children = Vec::new();
        #[cfg(target_os = "macos")]
        {
            for (service_type, port, properties) in &services {
                let dns_sd_type = service_type
                    .trim_end_matches(".local.")
                    .trim_end_matches(".local");
                let mut cmd = tokio::process::Command::new("/usr/bin/dns-sd");
                cmd.arg("-R")
                    .arg(&identity.name)
                    .arg(dns_sd_type)
                    .arg("local.")
                    .arg(port.to_string());
                for (k, v) in properties {
                    cmd.arg(format!("{k}={v}"));
                }
                cmd.kill_on_drop(true);
                cmd.stdout(std::process::Stdio::null());
                cmd.stderr(std::process::Stdio::null());
                match cmd.spawn() {
                    Ok(child) => {
                        dns_sd_children.push(child);
                        info!("registered {}.{service_type} on {ip}:{port} (via macOS mDNSResponder)", identity.name);
                    }
                    Err(e) => {
                        warn!("failed to spawn /usr/bin/dns-sd for {service_type}: {e}");
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }

        #[cfg(not(target_os = "macos"))]
        let mut mdns = AdvertisedMdns {
            daemon: ServiceDaemon::new().map_err(|e| Error::Mdns(e.to_string()))?,
            fullnames: Vec::new(),
        };
        #[cfg(not(target_os = "macos"))]
        {
            let host_name = format!("fakeatv-{}.local.", hex::encode(identity.mac_bytes));
            for (service_type, port, properties) in services {
                let info = ServiceInfo::new(
                    service_type,
                    &identity.name,
                    &host_name,
                    ip.to_string(),
                    port,
                    &properties[..],
                )
                .map_err(|e| Error::Mdns(e.to_string()))?;
                let name = info.get_fullname().to_string();
                mdns.daemon.register(info).map_err(|e| Error::Mdns(e.to_string()))?;
                mdns.fullnames.push(name);
                info!("registered {}.{service_type} on {ip}:{port}", identity.name);
            }
        }

        info!("fake Apple TV started");
        info!("Name      : \"{}\"", identity.name);
        info!("Device ID : {}", identity.device_id);
        info!("Server ID : {}", identity.server_identifier);
        info!("MRP is disabled until its client authentication is verified");
        info!("Companion : {ip}:{companion_port}");
        info!("AirPlay   : {ip}:{airplay_port}");
        if let Some(port) = actual_ui_port {
            info!("Debug UI  : http://127.0.0.1:{port}");
        }

        Ok(Self {
            config,
            identity,
            ip,
            mrp_port,
            companion_port,
            airplay_port,
            ui_port: actual_ui_port,
            inspector,
            media_hub,
            mouse_mode,
            trackpad_mode,
            delegate,
            shutdown_tx,
            tasks,
            #[cfg(target_os = "macos")]
            dns_sd_children,
            #[cfg(not(target_os = "macos"))]
            mdns,
        })
    }

    pub fn config(&self) -> &AtvConfig {
        &self.config
    }

    pub fn identity(&self) -> &DeviceIdentity {
        &self.identity
    }

    pub fn media_hub(&self) -> Arc<MediaHub> {
        self.media_hub.clone()
    }

    pub async fn update_media_info(&self, info: MediaInfo) {
        self.media_hub.update(info).await;
    }

    /// The LAN address the services advertise.
    pub fn ip(&self) -> Ipv4Addr {
        self.ip
    }

    pub fn mrp_port(&self) -> u16 {
        self.mrp_port
    }

    pub fn companion_port(&self) -> u16 {
        self.companion_port
    }

    pub fn airplay_port(&self) -> u16 {
        self.airplay_port
    }

    pub fn ui_port(&self) -> Option<u16> {
        self.ui_port
    }

    pub fn inspector(&self) -> Arc<InspectorHub> {
        self.inspector.clone()
    }

    pub fn trackpad_mode_arc(&self) -> Arc<AtomicU8> {
        self.trackpad_mode.clone()
    }

    pub fn trackpad_mode(&self) -> TrackpadMode {
        TrackpadMode::from_u8(self.trackpad_mode.load(Ordering::SeqCst))
    }

    pub fn set_trackpad_mode(&self, mode: TrackpadMode) {
        self.trackpad_mode.store(mode as u8, Ordering::SeqCst);
        self.mouse_mode.store(mode.is_mouse(), Ordering::SeqCst);
        self.delegate.on_trackpad_mode_changed(mode);
        self.inspector.emit(
            "mode_changed",
            &format!("{{\"mode\":\"{}\",\"mouse_mode\":{}}}", mode.as_str(), mode.is_mouse()),
        );
        crate::settings::UserSettings::update_trackpad_mode(mode.as_str());
    }

    pub fn cycle_trackpad_mode(&self) -> TrackpadMode {
        let current = self.trackpad_mode();
        let new_mode = current.next();
        self.set_trackpad_mode(new_mode);
        new_mode
    }

    pub fn mouse_mode_arc(&self) -> Arc<AtomicBool> {
        self.mouse_mode.clone()
    }

    pub fn is_mouse_mode(&self) -> bool {
        self.mouse_mode.load(Ordering::SeqCst)
    }

    pub fn is_idle_mode(&self) -> bool {
        self.trackpad_mode.load(Ordering::SeqCst) == TrackpadMode::Idle as u8
    }

    pub fn set_mouse_mode(&self, enabled: bool) {
        self.set_trackpad_mode(if enabled { TrackpadMode::Mouse } else { TrackpadMode::Direction });
    }

    pub fn toggle_mouse_mode(&self) -> bool {
        let new_mode = self.cycle_trackpad_mode();
        new_mode.is_mouse()
    }

    /// Unregister Bonjour services and stop all listeners.
    pub async fn stop(self) {
        let _ = self.shutdown_tx.send(true);

        #[cfg(target_os = "macos")]
        for mut child in self.dns_sd_children {
            let _ = child.kill().await;
        }

        #[cfg(not(target_os = "macos"))]
        drop(self.mdns);

        for task in self.tasks {
            let _ = task.await;
        }
    }
}

/// Bind `preferred`, falling back to an OS-assigned port when it is occupied.
/// The chosen port is advertised via Bonjour, so iOS finds the service either way.
async fn bind_with_fallback(preferred: u16, label: &str) -> Result<(TcpListener, u16)> {
    match TcpListener::bind((Ipv4Addr::UNSPECIFIED, preferred)).await {
        Ok(listener) => Ok((listener, preferred)),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
            let port = listener.local_addr()?.port();
            warn!(
                "{label} port {preferred} is already in use ({e}); \
                 falling back to ephemeral port {port}"
            );
            Ok((listener, port))
        }
        Err(e) => Err(e.into()),
    }
}

/// Return the IPv4 address used to reach the local network (UDP-connect
/// trick, like `fake_atv.detect_local_ip`).
pub fn detect_local_ip() -> Result<Ipv4Addr> {
    let sock = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    // A UDP connect sends nothing; it asks the kernel which route it would use.
    if let Ok(()) = sock.connect((Ipv4Addr::new(192, 0, 2, 1), 9)) {
        if let Ok(addr) = sock.local_addr() {
            if let std::net::IpAddr::V4(ip) = addr.ip() {
                if !ip.is_unspecified() && !ip.is_loopback() {
                    return Ok(ip);
                }
            }
        }
    }
    if let Ok(()) = sock.connect((Ipv4Addr::new(8, 8, 8, 8), 53)) {
        if let Ok(addr) = sock.local_addr() {
            if let std::net::IpAddr::V4(ip) = addr.ip() {
                if !ip.is_unspecified() && !ip.is_loopback() {
                    return Ok(ip);
                }
            }
        }
    }
    Err(Error::Protocol("unable to detect local IPv4 address".into()))
}

async fn companion_loop(
    listener: TcpListener,
    identity: DeviceIdentity,
    pin: u32,
    trust: crate::controller_trust::ControllerTrust,
    delegate: Arc<dyn AtvDelegate>,
    inspector: Arc<InspectorHub>,
    trackpad_mode: Arc<AtomicU8>,
    mouse_mode: Arc<AtomicBool>,
    shutdown: watch::Receiver<bool>,
) {
    let mut registry = DeviceRegistry::new(Duration::from_secs(24 * 3600));
    registry.trust = trust;
    let registry = Arc::new(Mutex::new(registry));
    let active_tracker = Arc::new(Mutex::new(ActiveConnectionTracker::new()));
    serve_clients(listener, shutdown, 8, "Companion", move |stream| {
        handle_companion(
            stream, identity.clone(), pin, delegate.clone(), inspector.clone(),
            trackpad_mode.clone(), mouse_mode.clone(), registry.clone(), active_tracker.clone(),
        )
    }).await;
}

async fn handle_companion(
    stream: TcpStream,
    identity: DeviceIdentity,
    pin: u32,
    delegate: Arc<dyn AtvDelegate>,
    inspector: Arc<InspectorHub>,
    trackpad_mode: Arc<AtomicU8>,
    mouse_mode: Arc<AtomicBool>,
    registry: Arc<Mutex<DeviceRegistry>>,
    active_tracker: Arc<Mutex<ActiveConnectionTracker>>,
) {
    let peer_addr = stream.peer_addr().ok();
    let peer = peer_addr
        .as_ref()
        .map(|a| a.to_string())
        .unwrap_or_else(|| "?".into());
    let peer_ip = peer_addr
        .map(|a| a.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));

    info!("companion client connected: {peer}");
    inspector.add_client(&peer);
    delegate.on_event(EventKind::ClientConnected, &peer);
    inspector.emit("client_connected", &format!("{{\"peer\":\"{peer}\"}}"));

    let session_established = Arc::new(AtomicBool::new(false));
    let (conn_id, mut abort_rx) = {
        let mut tracker = active_tracker.lock().await;
        tracker.register(peer_ip, session_established.clone())
    };

    let (mut reader, writer) = stream.into_split();
    let writer = Arc::new(Mutex::new(writer));
    let mut session = CompanionSession::new(
        writer,
        delegate.clone(),
        &identity,
        pin,
        mouse_mode,
        trackpad_mode,
        inspector.clone(),
        registry,
        active_tracker.clone(),
        conn_id,
        peer_ip.to_string(),
        session_established,
    );
    let timeout_deadline = session.timeout_deadline();
    let mut disconnect_reason = "peer_closed".to_string();

    const MAX_FRAME_LENGTH: usize = 2 * 1024 * 1024; // 2MB protection against malformed frames

    let initial_deadline = tokio::time::Instant::now() + Duration::from_secs(180);
    loop {
        let mut deadline = *timeout_deadline.lock().await;
        if !session.is_established() {
            deadline = Some(deadline.unwrap_or(initial_deadline).min(initial_deadline));
        }
        let timeout_fut = async {
            if let Some(dl) = deadline {
                tokio::time::sleep_until(dl).await;
                true
            } else {
                std::future::pending::<bool>().await
            }
        };

        let mut header = [0u8; 4];
        tokio::select! {
            res = reader.read_exact(&mut header) => {
                match res {
                    Ok(_) => {}
                    Err(e) => {
                        if e.kind() != std::io::ErrorKind::UnexpectedEof {
                            disconnect_reason = format!("error:{e}");
                        }
                        break;
                    }
                }
            }
            _ = abort_rx.changed() => {
                disconnect_reason = "superseded".to_string();
                info!("companion connection from {peer} superseded by new connection");
                break;
            }
            _ = timeout_fut => {
                if !session.is_established() {
                    disconnect_reason = "sessionless_timeout".to_string();
                    info!("companion connection from {peer} timed out without remote session; closing to free channel");
                    break;
                }
                *timeout_deadline.lock().await = None;
                continue;
            }
        }
        let Some(frame_type) = FrameType::from_u8(header[0]) else {
            disconnect_reason = format!("error:unknown frame type {}", header[0]);
            warn!("unknown frame type {}", header[0]);
            break;
        };
        let length = u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize;
        if length > MAX_FRAME_LENGTH {
            disconnect_reason = format!("error:frame too large ({length} bytes)");
            warn!("companion frame exceeds limit: {length} bytes from {peer}");
            break;
        }
        let mut payload = vec![0u8; length];
        if !matches!(
            tokio::time::timeout(Duration::from_secs(20), reader.read_exact(&mut payload)).await,
            Ok(Ok(_))
        ) {
            disconnect_reason = "incomplete_frame".into();
            break;
        }
        debug!("companion frame={:?} length={length}", frame_type);
        match tokio::time::timeout(Duration::from_secs(20), session.handle_frame(frame_type, &payload, &header)).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => { disconnect_reason = format!("error:{e}"); break; }
            Err(_) => { disconnect_reason = "frame_timeout".into(); break; }
        }
    }

    {
        let mut tracker = active_tracker.lock().await;
        tracker.unregister(conn_id);
    }

    info!("companion client disconnected: {peer}");
    inspector.remove_client(&peer);
    delegate.on_event(
        EventKind::ClientDisconnected,
        &format!("{peer} reason={disconnect_reason}"),
    );
    inspector.emit(
        "client_disconnected",
        &format!("{{\"peer\":\"{peer}\",\"reason\":\"{disconnect_reason}\"}}"),
    );
}

const DASHBOARD_HTML: &str = include_str!("dashboard.html");

async fn ui_loop(
    listener: TcpListener,
    inspector: Arc<InspectorHub>,
    delegate: Arc<dyn AtvDelegate>,
    media_hub: Arc<MediaHub>,
    trackpad_mode: Arc<AtomicU8>,
    mouse_mode: Arc<AtomicBool>,
    device_name: String,
    shutdown: watch::Receiver<bool>,
) {
    serve_clients(listener, shutdown, 8, "Debug UI", move |stream| {
        handle_ui_client(
            stream, inspector.clone(), delegate.clone(), media_hub.clone(),
            trackpad_mode.clone(), mouse_mode.clone(), device_name.clone(),
        )
    }).await;
}

// A browser may reach a loopback listener even when its own page is remote.
// Only serve our actual local authority; do not make the control API a CORS API.
async fn read_ui_request(reader: &mut (impl AsyncRead + Unpin), port: u16)
    -> Option<(String, String, serde_json::Value)>
{
    let mut buffer = vec![0; 8192];
    let mut read = 0;
    let (header_len, method, path, body_len) = loop {
        if read >= 4096 { return None; }
        let count = reader.read(&mut buffer[read..4096]).await.ok()?;
        if count == 0 { return None; }
        read += count;
        let mut slots = [httparse::EMPTY_HEADER; 32];
        let mut request = httparse::Request::new(&mut slots);
        let httparse::Status::Complete(end) = request.parse(&buffer[..read]).ok()? else { continue; };
        let mut host = None;
        let mut origin = None;
        let mut length = None;
        let mut json = false;
        for header in request.headers.iter() {
            let value = std::str::from_utf8(header.value).ok()?.trim();
            if header.name.eq_ignore_ascii_case("host") {
                if host.replace(value).is_some() { return None; }
            } else if header.name.eq_ignore_ascii_case("origin") {
                if origin.replace(value).is_some() { return None; }
            } else if header.name.eq_ignore_ascii_case("content-length") {
                if length.replace(value.parse::<usize>().ok()?).is_some() { return None; }
            } else if header.name.eq_ignore_ascii_case("content-type") {
                json = value.split(';').next()?.trim().eq_ignore_ascii_case("application/json");
            } else if header.name.eq_ignore_ascii_case("transfer-encoding")
                || (header.name.eq_ignore_ascii_case("sec-fetch-site")
                    && !matches!(value, "same-origin" | "none")) {
                return None;
            }
        }
        let host = host?;
        let local = ["127.0.0.1", "localhost"].iter().any(|name| {
            host.eq_ignore_ascii_case(&format!("{name}:{port}")) || (port == 80 && host.eq_ignore_ascii_case(name))
        });
        if !local || origin.is_some_and(|o| !o.eq_ignore_ascii_case(&format!("http://{host}"))) {
            return None;
        }
        let method = request.method?;
        if method == "POST" && !json { return None; }
        let length = length.unwrap_or(0);
        if length > 4096 { return None; }
        break (end, method.to_owned(), request.path?.to_owned(), length);
    };
    let end = header_len + body_len;
    if read < end { reader.read_exact(&mut buffer[read..end]).await.ok()?; }
    let body = if body_len == 0 { serde_json::Value::Null }
        else { serde_json::from_slice(&buffer[header_len..end]).ok()? };
    Some((method, path, body))
}

fn escape_json(s: &str) -> String {
    // Callers embed the already-escaped contents between JSON quotes.
    let quoted = serde_json::Value::String(s.to_owned()).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

async fn handle_ui_client(
    mut stream: TcpStream,
    inspector: Arc<InspectorHub>,
    delegate: Arc<dyn AtvDelegate>,
    media_hub: Arc<MediaHub>,
    trackpad_mode: Arc<AtomicU8>,
    mouse_mode: Arc<AtomicBool>,
    device_name: String,
) {
    use tokio::io::AsyncWriteExt;

    let Ok(addr) = stream.local_addr() else { return; };
    let (method, raw_path, body) = match tokio::time::timeout(
        Duration::from_secs(5), read_ui_request(&mut stream, addr.port())
    ).await {
        Ok(Some(request)) => request,
        _ => {
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            return;
        }
    };
    let path = raw_path.split('?').next().unwrap_or(&raw_path);
    match (method.as_str(), path) {
        ("GET", "/") | ("GET", "/index.html") => {
            let body = DASHBOARD_HTML.as_bytes();
            let header = format!(
                "HTTP/1.1 200 OK\r\n\
                 Content-Type: text/html; charset=utf-8\r\n\
                 Content-Security-Policy: frame-ancestors 'none'\r\n\
                 X-Frame-Options: DENY\r\n\
                 Content-Length: {}\r\n\
                 Connection: close\r\n\
                 \r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes()).await;
            let _ = stream.write_all(body).await;
            let _ = stream.flush().await;
        }
        ("GET", "/events") => {
            let header = "HTTP/1.1 200 OK\r\n\
                          Content-Type: text/event-stream\r\n\
                          Cache-Control: no-cache\r\n\
                          Connection: keep-alive\r\n\
                          \r\n";
            if stream.write_all(header.as_bytes()).await.is_err() {
                return;
            }
            if stream.flush().await.is_err() {
                return;
            }

            let (history, mut rx) = inspector.subscribe();
            for item in history {
                let msg = format!("data: {item}\n\n");
                if stream.write_all(msg.as_bytes()).await.is_err() {
                    return;
                }
            }
            let _ = stream.flush().await;

            let mut ping_interval = tokio::time::interval(std::time::Duration::from_secs(15));
            loop {
                tokio::select! {
                    msg = rx.recv() => {
                        match msg {
                            Ok(packet) => {
                                let sse = format!("data: {packet}\n\n");
                                if stream.write_all(sse.as_bytes()).await.is_err() {
                                    break;
                                }
                                if stream.flush().await.is_err() {
                                    break;
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(_) => break,
                        }
                    }
                    _ = ping_interval.tick() => {
                        if stream.write_all(b": ping\n\n").await.is_err() {
                            break;
                        }
                        if stream.flush().await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
        ("POST", "/api/action") => {
            if !body.is_null() {
                if let Some(button) = body.get("button").and_then(serde_json::Value::as_str) {
                    if button == "toggle_mode" {
                        let cur_mode = TrackpadMode::from_u8(trackpad_mode.load(Ordering::SeqCst));
                        let new_mode = cur_mode.next();
                        trackpad_mode.store(new_mode as u8, Ordering::SeqCst);
                        mouse_mode.store(new_mode.is_mouse(), Ordering::SeqCst);
                        delegate.on_trackpad_mode_changed(new_mode);
                        inspector.emit(
                            "mode_changed",
                            &format!("{{\"mode\":\"{}\",\"mouse_mode\":{}}}", new_mode.as_str(), new_mode.is_mouse()),
                        );
                        crate::settings::UserSettings::update_trackpad_mode(new_mode.as_str());
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{{\"status\":\"ok\",\"mode\":\"{}\",\"mouse_mode\":{}}}",
                            new_mode.as_str(),
                            new_mode.is_mouse()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        return;
                    }
                    delegate.on_button(button);
                    inspector.emit("button", &serde_json::json!({"name":button}).to_string());
                    let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}";
                    let _ = stream.write_all(resp.as_bytes()).await;
                    return;
                }
            }
            let resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n";
            let _ = stream.write_all(resp.as_bytes()).await;
        }
        ("POST", "/api/mode") => {
            if !body.is_null() {
                let mode = body.get("mode").unwrap_or(&body).as_str().and_then(TrackpadMode::from_str_opt)
                    .or_else(|| body.get("mouse_mode").unwrap_or(&body).as_bool()
                        .map(|mouse| if mouse { TrackpadMode::Mouse } else { TrackpadMode::Direction }));
                let Some(new_mode) = mode else {
                    let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n").await;
                    return;
                };
                trackpad_mode.store(new_mode as u8, Ordering::SeqCst);
                mouse_mode.store(new_mode.is_mouse(), Ordering::SeqCst);
                delegate.on_trackpad_mode_changed(new_mode);
                inspector.emit(
                    "mode_changed",
                    &format!("{{\"mode\":\"{}\",\"mouse_mode\":{}}}", new_mode.as_str(), new_mode.is_mouse()),
                );
                crate::settings::UserSettings::update_trackpad_mode(new_mode.as_str());
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{{\"status\":\"ok\",\"mode\":\"{}\",\"mouse_mode\":{}}}",
                    new_mode.as_str(),
                    new_mode.is_mouse()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                return;
            }
            let resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n";
            let _ = stream.write_all(resp.as_bytes()).await;
        }
        ("POST", "/api/toggle_mode") => {
            let cur_mode = TrackpadMode::from_u8(trackpad_mode.load(Ordering::SeqCst));
            let new_mode = cur_mode.next();
            trackpad_mode.store(new_mode as u8, Ordering::SeqCst);
            mouse_mode.store(new_mode.is_mouse(), Ordering::SeqCst);
            delegate.on_trackpad_mode_changed(new_mode);
            inspector.emit(
                "mode_changed",
                &format!("{{\"mode\":\"{}\",\"mouse_mode\":{}}}", new_mode.as_str(), new_mode.is_mouse()),
            );
            crate::settings::UserSettings::update_trackpad_mode(new_mode.as_str());
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{{\"status\":\"ok\",\"mode\":\"{}\",\"mouse_mode\":{}}}",
                new_mode.as_str(),
                new_mode.is_mouse()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            return;
        }
        ("POST", "/api/touchpad_settings") | ("POST", "/api/mouse_settings") | ("POST", "/api/speed") => {
            if !body.is_null() {
                let (cur_speed, cur_accel, cur_verbose) = delegate.get_touchpad_settings();
                let new_speed = body.get("speed").and_then(serde_json::Value::as_f64)
                    .unwrap_or(cur_speed)
                    .clamp(0.1, 10.0);
                let new_accel = body.get("accel").and_then(serde_json::Value::as_bool).unwrap_or(cur_accel);
                let new_verbose = body.get("verbose_events").and_then(serde_json::Value::as_bool)
                    .or_else(|| body.get("verbose").and_then(serde_json::Value::as_bool))
                    .unwrap_or(cur_verbose);

                let mut cur_mode = TrackpadMode::from_u8(trackpad_mode.load(Ordering::SeqCst));
                if let Some(m_str) = body.get("mode").and_then(serde_json::Value::as_str)
                    .or_else(|| body.get("trackpad_mode").and_then(serde_json::Value::as_str))
                {
                    if let Some(m) = TrackpadMode::from_str_opt(&m_str) {
                        cur_mode = m;
                        trackpad_mode.store(m as u8, Ordering::SeqCst);
                        mouse_mode.store(m.is_mouse(), Ordering::SeqCst);
                        delegate.on_trackpad_mode_changed(m);
                        inspector.emit(
                            "mode_changed",
                            &format!("{{\"mode\":\"{}\",\"mouse_mode\":{}}}", m.as_str(), m.is_mouse()),
                        );
                    }
                } else if let Some(new_mouse) = body.get("mouse_mode").and_then(serde_json::Value::as_bool) {
                    let m = if new_mouse { TrackpadMode::Mouse } else { TrackpadMode::Direction };
                    cur_mode = m;
                    trackpad_mode.store(m as u8, Ordering::SeqCst);
                    mouse_mode.store(m.is_mouse(), Ordering::SeqCst);
                    delegate.on_trackpad_mode_changed(m);
                    inspector.emit(
                        "mode_changed",
                        &format!("{{\"mode\":\"{}\",\"mouse_mode\":{}}}", m.as_str(), m.is_mouse()),
                    );
                }

                delegate.on_touchpad_settings_changed(new_speed, new_accel, new_verbose);
                crate::settings::UserSettings::update_all_with_mode(
                    new_speed,
                    new_accel,
                    new_verbose,
                    Some(cur_mode.as_str()),
                    Some(cur_mode.is_mouse()),
                );
                inspector.emit(
                    "touchpad_settings",
                    &format!(
                        "{{\"mode\":\"{}\",\"mouse_mode\":{},\"speed\":{new_speed:.2},\"accel\":{new_accel},\"verbose_events\":{new_verbose}}}",
                        cur_mode.as_str(),
                        cur_mode.is_mouse()
                    ),
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{{\"status\":\"ok\",\"mode\":\"{}\",\"mouse_mode\":{},\"speed\":{:.2},\"accel\":{},\"verbose_events\":{}}}",
                    cur_mode.as_str(), cur_mode.is_mouse(), new_speed, new_accel, new_verbose
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                return;
            }
            let resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n";
            let _ = stream.write_all(resp.as_bytes()).await;
        }
        ("GET", "/api/status") | ("GET", "/api/mode") => {
            let cur_mode = TrackpadMode::from_u8(trackpad_mode.load(Ordering::SeqCst));
            let is_mouse = cur_mode.is_mouse();
            let (speed, accel, verbose_events) = delegate.get_touchpad_settings();
            let screen_json = match delegate.get_screen_size() {
                Some((w, h)) => format!("[{},{}]", w.round() as u32, h.round() as u32),
                None => "null".to_string(),
            };
            let (client_conn, client_peer, session_ready) = inspector.get_client_info();
            let peer_json = match client_peer {
                Some(p) => format!("\"{p}\""),
                None => "null".to_string(),
            };
            let audio_json = match delegate.get_audio_state() {
                Some((vol, muted)) => format!("{{\"volume\":{vol:.2},\"muted\":{muted}}}"),
                None => "null".to_string(),
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{{\"status\":\"ok\",\"server_online\":true,\"mode\":\"{}\",\"mouse_mode\":{},\"device_name\":\"{}\",\"mouse_speed\":{:.2},\"mouse_accel\":{},\"verbose_events\":{},\"screen_size\":{},\"client_connected\":{},\"client_peer\":{},\"session_ready\":{},\"audio\":{}}}",
                cur_mode.as_str(), is_mouse, escape_json(&device_name), speed, accel, verbose_events, screen_json, client_conn, peer_json, session_ready, audio_json
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            return;
        }
        ("GET", "/nowplaying") => {
            if let Some(m) = media_hub.get().await {
                let has_art = m.artwork.is_some();
                let title = escape_json(&m.title);
                let artist = escape_json(&m.artist);
                let album = escape_json(&m.album);
                let app_name = escape_json(&m.app_name);
                let app_id = escape_json(&m.app_bundle_id);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{{\"status\":\"ok\",\"has_media\":true,\"media\":{{\"title\":\"{}\",\"artist\":\"{}\",\"album\":\"{}\",\"app_name\":\"{}\",\"app_bundle_id\":\"{}\",\"duration\":{:.3},\"elapsed\":{:.3},\"rate\":{:.2},\"is_playing\":{},\"has_artwork\":{}}}}}",
                    title, artist, album, app_name, app_id, m.duration, m.elapsed, m.rate, m.is_playing, has_art
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            } else {
                let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"status\":\"ok\",\"has_media\":false,\"media\":null}";
                let _ = stream.write_all(resp.as_bytes()).await;
            }
            return;
        }
        ("GET", "/nowplaying/artwork") => {
            if let Some(m) = media_hub.get().await {
                if let Some(art) = m.artwork {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        art.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(&art).await;
                    return;
                }
            }
            let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(resp.as_bytes()).await;
            return;
        }
        ("POST", "/nowplaying/command") => {
            if !body.is_null() {
                if let Some(cmd) = body.get("command").and_then(serde_json::Value::as_str) {
                    delegate.on_media_command(cmd, 0);
                    let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}";
                    let _ = stream.write_all(resp.as_bytes()).await;
                    return;
                }
            }
            let resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(resp.as_bytes()).await;
            return;
        }
        ("GET", "/favicon.ico") => {
            let resp = "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(resp.as_bytes()).await;
        }
        _ => {
            let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(resp.as_bytes()).await;
        }
    }
}

async fn airplay_loop(
    listener: TcpListener,
    identity: DeviceIdentity,
    shutdown: watch::Receiver<bool>,
) {
    serve_clients(listener, shutdown, 8, "AirPlay", move |stream| {
        handle_airplay(stream, identity.clone())
    }).await;
}

/// Own every accepted connection for exactly the listener's lifetime. In
/// particular a debug SSE stream must not retain an old delegate after Stop.
async fn serve_clients<F, Fut>(
    listener: TcpListener, mut shutdown: watch::Receiver<bool>, max: usize,
    label: &str, mut handle: F,
) where
    F: FnMut(TcpStream) -> Fut,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let mut clients = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = shutdown.changed() => break,
            Some(result) = clients.join_next(), if !clients.is_empty() => {
                if let Err(e) = result { warn!("{label} client ended: {e}"); }
            }
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) if clients.len() < max => { clients.spawn(handle(stream)); }
                Ok(_) => {}
                Err(e) => {
                    warn!("{label} accept failed: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
        }
    }
    clients.shutdown().await;
}

async fn handle_airplay(mut stream: TcpStream, identity: DeviceIdentity) {
    let peer = peer_string(&stream);
    debug!("AirPlay client connected: {peer}");
    let header = match tokio::time::timeout(Duration::from_secs(5), read_discovery_header(&mut stream)).await {
        Ok(Some(header)) => header,
        _ => return,
    };
    let req = String::from_utf8_lossy(&header);

    let is_rtsp = req.starts_with("GET ") && req.contains("RTSP/1.0");
    let proto = if is_rtsp { "RTSP/1.0" } else { "HTTP/1.1" };

    let mut cseq_header = String::new();
    for line in req.lines() {
        if line.to_ascii_lowercase().starts_with("cseq:") {
            let val = line[5..].trim();
            cseq_header = format!("CSeq: {val}\r\n");
            break;
        }
    }

    let plist = airplay_info_plist(&identity);

    let response = format!(
        "{proto} 200 OK\r\n\
        {cseq_header}\
        Content-Type: text/x-apple-plist+xml\r\n\
        Content-Length: {}\r\n\
        Server: AirTunes/715.2\r\n\
        \r\n\
        {plist}",
        plist.len()
    );

    use tokio::io::AsyncWriteExt;
    let _ = stream.write_all(response.as_bytes()).await;
}

// The first read is not necessarily a complete HTTP/RTSP header.
async fn read_discovery_header(reader: &mut (impl AsyncRead + Unpin)) -> Option<Vec<u8>> {
    let mut buf = [0; 4096];
    let mut n = 0;
    while n < buf.len() {
        let count = reader.read(&mut buf[n..]).await.ok()?;
        if count == 0 { return None; }
        let start = n.saturating_sub(3);
        n += count;
        if let Some(end) = buf[start..n].windows(4).position(|w| w == b"\r\n\r\n") {
            return Some(buf[..start + end + 4].to_vec());
        }
    }
    None
}

fn xml_text(s: &str) -> String {
    // Character data, not an attribute. Replace characters XML 1.0 cannot represent.
    s.chars().map(|c| match c {
        '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}' => c,
        _ => '\u{fffd}',
    }).collect::<String>().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn airplay_info_plist(identity: &DeviceIdentity) -> String {
    let pk = {
        let mut h = sha2::Sha256::new();
        h.update(b"pk:");
        h.update(identity.server_identifier.as_bytes());
        hex::encode(&h.finalize()[..16])
    };

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
        <plist version=\"1.0\">\n\
        <dict>\n\
            <key>deviceID</key>\n\
            <string>{}</string>\n\
            <key>features</key>\n\
            <integer>1518338039</integer>\n\
            <key>flags</key>\n\
            <integer>68</integer>\n\
            <key>model</key>\n\
            <string>{}</string>\n\
            <key>name</key>\n\
            <string>{}</string>\n\
            <key>pi</key>\n\
            <string>{}</string>\n\
            <key>pk</key>\n\
            <string>{}</string>\n\
            <key>protocolVersion</key>\n\
            <string>1.1</string>\n\
            <key>sourceVersion</key>\n\
            <string>{}</string>\n\
            <key>statusFlags</key>\n\
            <integer>68</integer>\n\
            <key>vv</key>\n\
            <integer>2</integer>\n\
        </dict>\n\
        </plist>",
        xml_text(&identity.device_id),
        DEVICE_MODEL,
        xml_text(&identity.name),
        xml_text(&identity.server_identifier),
        pk,
        SOURCE_VERSION,
    )
}

fn peer_string(stream: &TcpStream) -> String {
    stream
        .peer_addr()
        .map(|a: SocketAddr| a.to_string())
        .unwrap_or_else(|_| "?".into())
}


#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn local_dashboard_reads_fragmented_json_as_one_request() {
        let data = br#"{"button":"play_pause"}"#;
        let mut packet = format!("POST /api/action HTTP/1.1\r\nHost: localhost:8765\r\nOrigin: http://localhost:8765\r\nSec-Fetch-Site: same-origin\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\n\r\n", data.len()).into_bytes();
        packet.extend(data);
        let (mut writer, mut reader) = tokio::io::duplex(1);
        let (_, request) = tokio::join!(writer.write_all(&packet), read_ui_request(&mut reader, 8765));
        let (method, path, body) = request.unwrap();
        assert_eq!((method.as_str(), path.as_str()), ("POST", "/api/action"));
        assert_eq!(body["button"], "play_pause");
    }

    #[tokio::test]
    async fn retained_bookmark_for_a_different_port_is_not_this_dashboard() {
        let mut bytes = &b"GET / HTTP/1.1\r\nHost: localhost:8765\r\n\r\n"[..];
        assert!(read_ui_request(&mut bytes, 8766).await.is_none());
    }

    #[test]
    fn airplay_plist_roundtrips_a_display_name() {
        let identity = DeviceIdentity {
            name: "Кино & TV <home>".into(), device_id: "02:22:33:44:55:66".into(),
            mac_bytes: [0; 6], server_identifier: "demo".into(), unique_id: "demo".into(),
            private_key: [0; 32],
        };
        let xml = airplay_info_plist(&identity);
        let plist = plist::Value::from_reader_xml(xml.as_bytes()).unwrap();
        assert_eq!(plist.as_dictionary().unwrap()["name"].as_string(), Some(identity.name.as_str()));
    }

    #[tokio::test]
    async fn discovery_header_is_independent_of_read_boundaries() {
        const HEADER: &[u8] = b"GET /info RTSP/1.0\r\nCSeq: 2\r\n\r\n";
        // A 1-byte in-memory transport forces arbitrary network segmentation.
        let (mut writer, mut reader) = tokio::io::duplex(1);
        let write = async { writer.write_all(HEADER).await.unwrap() };
        let (_, header) = tokio::join!(write, read_discovery_header(&mut reader));
        assert_eq!(header.as_deref(), Some(HEADER));
    }

    #[tokio::test]
    async fn stopping_listener_joins_idle_clients() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, shutdown) = watch::channel(false);
        let (ready, mut entered) = tokio::sync::mpsc::channel(1);
        let task = tokio::spawn(serve_clients(listener, shutdown, 1, "test", move |mut stream| {
            let ready = ready.clone();
            async move {
                ready.send(()).await.unwrap();
                std::future::pending::<()>().await;
                let _ = stream.shutdown().await;
            }
        }));
        let mut client = TcpStream::connect(addr).await.unwrap();
        entered.recv().await.unwrap();
        stop.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(2), task).await.unwrap().unwrap();
        assert_eq!(client.read(&mut [0]).await.unwrap(), 0);
    }
}
