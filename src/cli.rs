use crate::error::{AppError, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Parser)]
#[command(
    name = "lsend",
    version,
    about = "A scriptable LocalSend-compatible command-line peer"
)]
pub struct Cli {
    /// Device name advertised to other LocalSend peers.
    #[arg(long, global = true, env = "LSEND_ALIAS")]
    pub alias: Option<String>,

    /// Directory containing the persistent TLS identity.
    #[arg(long, global = true, env = "LSEND_CONFIG_DIR")]
    pub config_dir: Option<PathBuf>,

    /// Emit machine-readable JSON Lines.
    #[arg(long, global = true)]
    pub json: bool,

    /// Increase diagnostic logging (-v for info, -vv for debug).
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Find reachable LocalSend devices.
    Discover(DiscoverArgs),

    /// Send one or more files.
    Send(SendArgs),

    /// Send a text message without guessing whether an argument is a path.
    Text(TextArgs),

    /// Receive files in the foreground.
    Receive(ReceiveArgs),
}

#[derive(Clone, Debug)]
pub struct Context {
    pub alias: String,
    pub config_dir: PathBuf,
    pub json: bool,
}

impl Cli {
    pub fn context(&self) -> Result<Context> {
        let alias = self
            .alias
            .clone()
            .unwrap_or_else(default_alias)
            .trim()
            .to_string();
        if alias.is_empty() {
            return Err(AppError::input("--alias cannot be empty"));
        }
        let config_dir = match self.config_dir.clone() {
            Some(path) if path.is_absolute() => path,
            Some(_) => return Err(AppError::input("--config-dir must be an absolute path")),
            None => default_config_dir(),
        };
        Ok(Context {
            alias,
            config_dir,
            json: self.json,
        })
    }
}

#[derive(Debug, Args)]
pub struct DiscoverArgs {
    /// How long to listen and probe for devices.
    #[arg(long, default_value = "3s", value_parser = parse_duration)]
    pub timeout: Duration,

    /// Fall back to probing each local IPv4 /24 subnet.
    #[arg(long)]
    pub scan: bool,

    /// HTTP listener port advertised during discovery (0 chooses a free port).
    #[arg(long, default_value_t = 0)]
    pub listen_port: u16,
}

#[derive(Debug, Args)]
pub struct SendArgs {
    /// Alias, fingerprint, IP:port, or http(s)://host:port.
    #[arg(long, value_name = "TARGET")]
    pub to: String,

    /// PIN required by the receiver.
    #[arg(long, env = "LSEND_PIN", hide_env_values = true)]
    pub pin: Option<String>,

    /// How long to discover an alias or contact a direct target.
    #[arg(long, default_value = "5s", value_parser = parse_duration)]
    pub timeout: Duration,

    /// HTTP listener port advertised while sending (0 chooses a free port).
    #[arg(long, default_value_t = 0)]
    pub listen_port: u16,

    /// Skip the pre-transfer SHA-256 pass.
    #[arg(long)]
    pub no_checksum: bool,

    /// Files to send. Every path must name a readable regular file.
    #[arg(required = true, value_name = "PATH")]
    pub paths: Vec<PathBuf>,
}

#[derive(Debug, Args)]
pub struct TextArgs {
    /// Alias, fingerprint, IP:port, or http(s)://host:port.
    #[arg(long, value_name = "TARGET")]
    pub to: String,

    /// PIN required by the receiver.
    #[arg(long, env = "LSEND_PIN", hide_env_values = true)]
    pub pin: Option<String>,

    /// How long to discover an alias or contact a direct target.
    #[arg(long, default_value = "5s", value_parser = parse_duration)]
    pub timeout: Duration,

    /// HTTP listener port advertised while sending (0 chooses a free port).
    #[arg(long, default_value_t = 0)]
    pub listen_port: u16,

    /// Text to send. Use `--` before text beginning with a dash.
    #[arg(required = true, trailing_var_arg = true)]
    pub text: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum AcceptPolicy {
    /// Ask on the terminal for every incoming file request.
    Prompt,
    /// Accept every incoming request. Use only on a trusted network.
    All,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub enum CollisionPolicy {
    /// Append " (1)", " (2)", and so on without overwriting.
    Rename,
    /// Atomically replace an existing destination file.
    Overwrite,
    /// Fail the uploaded file if its destination already exists.
    Reject,
}

#[derive(Debug, Args)]
pub struct ReceiveArgs {
    /// Directory where completed files are atomically published.
    #[arg(short, long, value_name = "DIR")]
    pub output: Option<PathBuf>,

    /// How incoming file requests are approved.
    #[arg(long, value_enum, default_value_t = AcceptPolicy::Prompt)]
    pub accept: AcceptPolicy,

    /// Require this PIN for incoming requests.
    #[arg(long, env = "LSEND_PIN", hide_env_values = true)]
    pub pin: Option<String>,

    /// Local HTTPS listener port (0 chooses a free port).
    #[arg(long, default_value_t = 53317)]
    pub port: u16,

    /// Exit after one accepted message or completed transfer session.
    #[arg(long)]
    pub once: bool,

    /// What to do when a destination name already exists.
    #[arg(long, value_enum, default_value_t = CollisionPolicy::Rename)]
    pub collision: CollisionPolicy,
}

fn parse_duration(value: &str) -> std::result::Result<Duration, String> {
    let duration = humantime::parse_duration(value).map_err(|error| error.to_string())?;
    if duration.is_zero() {
        return Err("duration must be greater than zero".to_string());
    }
    Ok(duration)
}

fn default_alias() -> String {
    gethostname::gethostname()
        .to_string_lossy()
        .trim_end_matches(".local")
        .to_string()
}

fn default_config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| dirs::home_dir().map(|home| home.join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("lsend")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_and_text_commands_are_unambiguous() {
        let send = Cli::try_parse_from(["lsend", "send", "--to", "phone", "missing.txt"])
            .expect("send parses");
        assert!(matches!(send.command, Command::Send(_)));

        let text = Cli::try_parse_from(["lsend", "text", "--to", "phone", "missing.txt"])
            .expect("text parses");
        assert!(matches!(text.command, Command::Text(_)));
    }

    #[test]
    fn zero_timeout_is_rejected() {
        assert!(Cli::try_parse_from(["lsend", "discover", "--timeout", "0s"]).is_err());
    }
}
