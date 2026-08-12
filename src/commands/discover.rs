use crate::cli::{Context, DiscoverArgs};
use crate::error::Result;
use crate::output::Emitter;
use crate::peer::Peer;
use crate::target::DeviceView;
use crate::util::terminal_safe;
use serde_json::json;

pub async fn run(context: Context, args: DiscoverArgs, output: Emitter) -> Result<()> {
    let mut peer = Peer::start(&context.config_dir, context.alias, args.listen_port, None).await?;
    if let Some(error) = peer.multicast_error() {
        output.status(
            "warning",
            json!({ "kind": "multicastUnavailable", "message": error }),
            format!("warning: multicast unavailable: {error}"),
        );
    }
    output.status(
        "listening",
        json!({ "port": peer.server.port(), "fingerprint": peer.identity.fingerprint }),
        format!(
            "Discovering for {}...",
            humantime::format_duration(args.timeout)
        ),
    );
    let devices = peer.discover_window(args.timeout, args.scan).await;
    let views: Vec<DeviceView> = devices.iter().map(DeviceView::from).collect();
    if output.is_json() {
        output.result("devices", json!({ "devices": views }), "");
    } else if views.is_empty() {
        output.result("devices", json!({ "devices": [] }), "No devices found.");
    } else {
        for device in &views {
            let addresses = device
                .channels
                .iter()
                .map(|channel| {
                    format!(
                        "{}://{}:{}",
                        channel.protocol,
                        terminal_safe(&channel.host, false),
                        channel.port
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            output.result(
                "device",
                device,
                format!(
                    "{}\t{}\t{}",
                    terminal_safe(&device.alias, false),
                    addresses,
                    device.fingerprint
                ),
            );
        }
    }
    peer.shutdown().await;
    Ok(())
}
