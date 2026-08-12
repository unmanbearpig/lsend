use crate::error::{AppError, Result};
use crate::identity::Identity;
use localsend::discovery::{
    DEFAULT_DISCOVERY_TIMEOUT, DeviceChannel, DeviceIdentity, DiscoveredDevice, DiscoveryConfig,
    DiscoveryHandle, HttpChannel, StatefulDevice,
};
use localsend::http::server::v2::{PrepareUploadDecisionV2, ServerEventV2};
use localsend::http::server::{ServerConfigV2, ServerHandle, start_with_port};
use localsend::model::discovery::ProtocolType;
use localsend::multicast::{DEFAULT_MULTICAST_GROUP, DEFAULT_MULTICAST_GROUP_V6, DEFAULT_PORT};
use localsend::util::interface::{InterfaceFilter, local_interface_addresses};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

pub struct Peer {
    pub identity: Arc<Identity>,
    pub discovery: Arc<DiscoveryHandle>,
    pub server: Arc<ServerHandle>,
    server_events: mpsc::Receiver<ServerEventV2>,
    server_stop: Option<oneshot::Sender<()>>,
    discovery_stop: Option<oneshot::Sender<()>>,
}

impl Peer {
    pub async fn start(
        config_dir: &std::path::Path,
        alias: String,
        requested_port: u16,
        pin: Option<String>,
    ) -> Result<Self> {
        let mut identity = Identity::load_or_generate(config_dir, alias, requested_port)?;
        let (server_tx, server_events) = mpsc::channel(128);
        let (server_stop, server_stop_rx) = oneshot::channel();
        let server = start_with_port(
            requested_port,
            Some(identity.tls_config()),
            identity.client_info(),
            None,
            Some(ServerConfigV2 {
                pin,
                verify_checksums: true,
                event_tx: server_tx,
            }),
            None,
            server_stop_rx,
        )
        .await
        .map_err(|error| AppError::Network(format!("could not start HTTPS listener: {error:#}")))?;
        identity.port = server.port();
        let identity = Arc::new(identity);
        let server = Arc::new(server);

        let (discovery_stop, discovery_stop_rx) = oneshot::channel();
        let discovery = Arc::new(
            localsend::discovery::start(
                DiscoveryConfig {
                    group: DEFAULT_MULTICAST_GROUP,
                    group_v6: Some(DEFAULT_MULTICAST_GROUP_V6),
                    port: DEFAULT_PORT,
                    interface_filter: InterfaceFilter::default(),
                    device: identity.multicast_device(),
                    identity: DeviceIdentity {
                        cert_pem: identity.cert_pem.clone(),
                        private_key_pem: identity.key_pem.clone(),
                    },
                    timeout: DEFAULT_DISCOVERY_TIMEOUT,
                    event_tx: None,
                },
                discovery_stop_rx,
            )
            .await,
        );

        Ok(Self {
            identity,
            discovery,
            server,
            server_events,
            server_stop: Some(server_stop),
            discovery_stop: Some(discovery_stop),
        })
    }

    pub fn multicast_error(&self) -> Option<String> {
        self.discovery
            .multicast_error()
            .map(|error| format!("{error:#}"))
    }

    pub async fn discover_window(&mut self, timeout: Duration, scan: bool) -> Vec<StatefulDevice> {
        let discovery = self.discovery.clone();
        let port = DEFAULT_PORT;
        let interface_ips =
            local_interface_addresses(&InterfaceFilter::default()).unwrap_or_default();
        let work = async move {
            if scan {
                let _ = discovery
                    .discover_staged(
                        Vec::new(),
                        interface_ips,
                        port,
                        ProtocolType::Https,
                        Duration::from_millis(750),
                    )
                    .await;
            } else {
                discovery.announce().await;
            }
        };
        tokio::pin!(work);
        let deadline = tokio::time::sleep(timeout);
        tokio::pin!(deadline);
        let mut work_done = false;
        let mut events_open = true;

        loop {
            tokio::select! {
                _ = &mut deadline => break,
                _ = &mut work, if !work_done => work_done = true,
                event = self.server_events.recv(), if events_open => {
                    match event {
                        Some(event) => self.handle_passive_event(event).await,
                        None => events_open = false,
                    }
                }
            }
        }

        self.discovery.devices()
    }

    pub async fn handle_passive_event(&self, event: ServerEventV2) {
        match event {
            ServerEventV2::Register { ip, info } => self.add_registered(ip.to_string(), info).await,
            ServerEventV2::PrepareUpload { decision_tx, .. } => {
                let _ = decision_tx.send(PrepareUploadDecisionV2::Decline);
            }
            ServerEventV2::FileUpload { .. }
            | ServerEventV2::SessionEnd { .. }
            | ServerEventV2::PrepareUploadAborted { .. }
            | ServerEventV2::CancelReceived { .. } => {}
        }
    }

    pub async fn add_registered(&self, host: String, info: localsend::http::dto_v2::RegisterDtoV2) {
        if info.fingerprint == self.identity.fingerprint {
            return;
        }
        let device = DiscoveredDevice {
            alias: info.alias,
            version: info.version,
            device_model: info.device_model,
            device_type: info.device_type,
            fingerprint: info.fingerprint,
            channel: DeviceChannel::Http(HttpChannel {
                host,
                port: info.port,
                protocol: info.protocol,
            }),
            download: info.download,
        };
        self.discovery.add_device(device).await;
    }

    pub async fn next_server_event(&mut self) -> Option<ServerEventV2> {
        self.server_events.recv().await
    }

    pub async fn shutdown(mut self) {
        if let Some(stop) = self.server_stop.take() {
            let _ = stop.send(());
        }
        if let Some(stop) = self.discovery_stop.take() {
            let _ = stop.send(());
        }
        let _ = tokio::time::timeout(Duration::from_secs(2), self.server.wait_stopped()).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), self.discovery.wait_stopped()).await;
    }
}
