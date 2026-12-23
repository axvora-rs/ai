//! Out-of-process plugin execution boundary.
//!
//! A plugin runs as a child process, never as an in-process Rust trait object.
//! The child receives a cleared environment, no inherited stderr, bounded
//! stdin/stdout pipes, an explicit executable, an optional OS sandbox launcher,
//! a deadline, and kill-on-drop semantics. This is a process boundary, not a
//! claim that a hostile binary cannot access the host filesystem or network;
//! deployments should add an OS sandbox launcher for that.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use thiserror::Error;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};

const MAX_ARGUMENTS: usize = 64;
const MAX_ARGUMENT_BYTES: usize = 4096;
const MAX_IO_BYTES: usize = 16 * 1024 * 1024;
const MAX_TIMEOUT: Duration = Duration::from_secs(120);
const MIN_TIMEOUT: Duration = Duration::from_millis(1);

/// Plugin process failures with bounded, non-secret messages.
#[derive(Debug, Error)]
pub enum PluginProcessError {
    #[error("plugin executable is invalid")]
    /// The executable is missing, relative, non-regular, or not executable.
    InvalidExecutable,
    #[error("plugin process configuration is invalid")]
    /// Arguments, limits, or deadline are outside their bounds.
    InvalidConfiguration,
    #[error("plugin request exceeds its configured limit")]
    /// The request exceeds the configured stdin limit.
    RequestTooLarge,
    #[error("plugin response exceeds its configured limit")]
    /// The response exceeds the configured stdout limit.
    ResponseTooLarge,
    #[error("plugin process could not be started")]
    /// The child could not be started.
    Spawn(#[source] std::io::Error),
    #[error("plugin process IO failed")]
    /// Writing stdin or reading stdout failed.
    Io(#[source] std::io::Error),
    #[error("plugin process exceeded its deadline")]
    /// The child did not finish before its deadline and was killed.
    TimedOut,
    #[error("plugin process exited unsuccessfully with code {0:?}")]
    /// The child exited unsuccessfully; the optional code is never a message.
    ExitStatus(Option<i32>),
}

/// OS sandbox launcher placed before the plugin executable.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SandboxLauncher {
    program: PathBuf,
    args: Vec<String>,
}

impl SandboxLauncher {
    /// Creates a launcher such as `sandbox-exec -f profile` or
    /// `bwrap --unshare-net --die-with-parent`.
    pub fn new(
        program: impl Into<PathBuf>,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Result<Self, PluginProcessError> {
        let program = program.into();
        validate_executable(&program)?;
        let args = args.into_iter().map(Into::into).collect::<Vec<_>>();
        validate_arguments(&args)?;
        Ok(Self { program, args })
    }

    /// Launcher executable.
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// Launcher arguments placed before the plugin executable.
    pub fn args(&self) -> &[String] {
        &self.args
    }
}

/// Reviewed plugin process configuration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PluginProcessConfig {
    executable: PathBuf,
    args: Vec<String>,
    sandbox: Option<SandboxLauncher>,
    working_directory: Option<PathBuf>,
    max_request_bytes: usize,
    max_response_bytes: usize,
    deadline: Duration,
}

impl PluginProcessConfig {
    /// Requires an existing regular executable path and conservative defaults.
    pub fn new(executable: impl Into<PathBuf>) -> Result<Self, PluginProcessError> {
        let executable = executable.into();
        validate_executable(&executable)?;
        Ok(Self {
            executable,
            args: Vec::new(),
            sandbox: None,
            working_directory: None,
            max_request_bytes: 1024 * 1024,
            max_response_bytes: 1024 * 1024,
            deadline: Duration::from_secs(10),
        })
    }

    /// Appends reviewed argument values.
    pub fn with_args(
        mut self,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Result<Self, PluginProcessError> {
        let args = args.into_iter().map(Into::into).collect::<Vec<_>>();
        validate_arguments(&args)?;
        self.args = args;
        Ok(self)
    }

    /// Prepends an OS sandbox launcher to the plugin command.
    pub fn with_sandbox(mut self, sandbox: SandboxLauncher) -> Self {
        self.sandbox = Some(sandbox);
        self
    }

    /// Sets the child working directory.
    pub fn with_working_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.working_directory = Some(directory.into());
        self
    }

    /// Sets bounded stdin/stdout limits.
    pub fn with_limits(
        mut self,
        request: usize,
        response: usize,
    ) -> Result<Self, PluginProcessError> {
        if request == 0 || response == 0 || request > MAX_IO_BYTES || response > MAX_IO_BYTES {
            return Err(PluginProcessError::InvalidConfiguration);
        }
        self.max_request_bytes = request;
        self.max_response_bytes = response;
        Ok(self)
    }

    /// Sets the whole-exchange deadline.
    pub fn with_deadline(mut self, deadline: Duration) -> Result<Self, PluginProcessError> {
        if !(MIN_TIMEOUT..=MAX_TIMEOUT).contains(&deadline) {
            return Err(PluginProcessError::InvalidConfiguration);
        }
        self.deadline = deadline;
        Ok(self)
    }

    fn argv(&self) -> (PathBuf, Vec<String>) {
        match &self.sandbox {
            Some(sandbox) => {
                let mut args = sandbox.args.clone();
                args.push(self.executable.to_string_lossy().into_owned());
                args.extend(self.args.iter().cloned());
                (sandbox.program.clone(), args)
            }
            None => (self.executable.clone(), self.args.clone()),
        }
    }

    fn command(&self) -> Command {
        let (program, args) = self.argv();
        let mut command = Command::new(program);
        command.args(args);
        if let Some(directory) = &self.working_directory {
            command.current_dir(directory);
        }
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        command
    }
}

fn validate_executable(path: &Path) -> Result<(), PluginProcessError> {
    if !path.is_absolute() {
        return Err(PluginProcessError::InvalidExecutable);
    }
    let metadata =
        std::fs::symlink_metadata(path).map_err(|_| PluginProcessError::InvalidExecutable)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(PluginProcessError::InvalidExecutable);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(PluginProcessError::InvalidExecutable);
        }
    }
    Ok(())
}

fn validate_arguments(args: &[String]) -> Result<(), PluginProcessError> {
    if args.len() > MAX_ARGUMENTS
        || args
            .iter()
            .any(|arg| arg.len() > MAX_ARGUMENT_BYTES || arg.contains('\0'))
    {
        return Err(PluginProcessError::InvalidConfiguration);
    }
    Ok(())
}

/// Executes one reviewed plugin binary.
pub struct PluginProcess {
    config: PluginProcessConfig,
}

impl PluginProcess {
    /// Wraps one reviewed configuration.
    pub fn new(config: PluginProcessConfig) -> Self {
        Self { config }
    }

    /// Sends one bounded request and returns one bounded response.
    pub async fn invoke(&self, request: &[u8]) -> Result<Vec<u8>, PluginProcessError> {
        if request.len() > self.config.max_request_bytes {
            return Err(PluginProcessError::RequestTooLarge);
        }
        let mut child = self
            .config
            .command()
            .spawn()
            .map_err(PluginProcessError::Spawn)?;
        let mut stdin = child.stdin.take().ok_or_else(|| {
            PluginProcessError::Io(std::io::Error::other("plugin stdin was not captured"))
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            PluginProcessError::Io(std::io::Error::other("plugin stdout was not captured"))
        })?;
        let request = request.to_vec();
        let limit = self.config.max_response_bytes;
        let exchange = async move {
            stdin.write_all(&request).await?;
            drop(stdin);
            let mut output = Vec::new();
            stdout
                .take((limit + 1) as u64)
                .read_to_end(&mut output)
                .await?;
            Ok::<_, std::io::Error>(output)
        };
        let result = match timeout(self.config.deadline, exchange).await {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(error)) => Err(PluginProcessError::Io(error)),
            Err(_) => Err(PluginProcessError::TimedOut),
        };
        let output = match result {
            Ok(output) => output,
            Err(error) => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                return Err(error);
            }
        };
        if output.len() > self.config.max_response_bytes {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(PluginProcessError::ResponseTooLarge);
        }
        let status = child.wait().await.map_err(PluginProcessError::Io)?;
        if !status.success() {
            return Err(PluginProcessError::ExitStatus(status.code()));
        }
        Ok(output)
    }
}

impl std::fmt::Debug for PluginProcess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PluginProcess")
            .field("executable", &self.config.executable)
            .field("sandboxed", &self.config.sandbox.is_some())
            .field("deadline", &self.config.deadline)
            .finish()
    }
}

/// Tool handler backed by an out-of-process plugin.
#[cfg(feature = "tools")]
pub struct ProcessToolHandler {
    process: PluginProcess,
}

#[cfg(feature = "tools")]
impl ProcessToolHandler {
    /// Wraps one reviewed plugin process as a tool handler.
    pub fn new(process: PluginProcess) -> Self {
        Self { process }
    }
}

#[cfg(feature = "tools")]
#[async_trait::async_trait]
impl crate::tools::ToolHandler for ProcessToolHandler {
    async fn execute(
        &self,
        _context: crate::tools::ToolExecutionContext,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, crate::tools::ToolError> {
        let request = serde_json::to_vec(&arguments)
            .map_err(|_| crate::tools::ToolError::SerializationFailed)?;
        let response = self
            .process
            .invoke(&request)
            .await
            .map_err(|_| crate::tools::ToolError::ExecutionFailed)?;
        serde_json::from_slice(&response).map_err(|_| crate::tools::ToolError::InvalidResult)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// Resolve system binaries through the real inode. Linux `/bin/sh` and
    /// `/usr/bin/env` are often symlinks; production validation rejects those.
    fn resolved(path: &str) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|error| panic!("resolve {path}: {error}"))
    }

    fn shell(script: &str) -> PluginProcessConfig {
        PluginProcessConfig::new(resolved("/bin/sh"))
            .and_then(|config| config.with_args(["-c", script]))
            .unwrap_or_else(|error| panic!("{error}"))
    }

    #[tokio::test]
    async fn round_trips_bounded_input_and_output() {
        let plugin = PluginProcess::new(shell("IFS= read -r value; printf '%s' \"$value\""));
        assert_eq!(
            plugin
                .invoke(b"hello\n")
                .await
                .unwrap_or_else(|error| panic!("{error}")),
            b"hello"
        );
    }

    #[tokio::test]
    async fn clears_the_parent_environment() {
        let plugin = PluginProcess::new(shell(
            "test -z \"$HOME\" && test -z \"$AXVORA_SECRET\" && echo clean",
        ));
        assert_eq!(
            plugin
                .invoke(b"")
                .await
                .unwrap_or_else(|error| panic!("{error}")),
            b"clean\n"
        );
    }

    #[test]
    fn sandbox_launcher_is_composed_before_the_plugin() {
        let env = resolved("/usr/bin/env");
        let sh = resolved("/bin/sh");
        let launcher = SandboxLauncher::new(&env, ["AXVORA_SANDBOX=active"])
            .unwrap_or_else(|error| panic!("{error}"));
        let config = shell("printf ok").with_sandbox(launcher);
        let (program, args) = config.argv();
        assert_eq!(program, env.as_path());
        assert_eq!(args[0], "AXVORA_SANDBOX=active");
        assert_eq!(args[1], sh.to_string_lossy());
        assert_eq!(args[2], "-c");
        assert_eq!(args[3], "printf ok");
    }

    #[tokio::test]
    async fn enforces_request_and_response_limits() {
        let plugin = PluginProcess::new(
            shell("while :; do printf '0123456789abcdef'; done")
                .with_limits(16, 16)
                .unwrap_or_else(|error| panic!("{error}")),
        );
        assert!(matches!(
            plugin.invoke(b"x").await,
            Err(PluginProcessError::ResponseTooLarge)
        ));
        assert!(matches!(
            plugin.invoke(&[0; 17]).await,
            Err(PluginProcessError::RequestTooLarge)
        ));
    }

    #[tokio::test]
    async fn kills_a_plugin_that_exceeds_its_deadline() {
        let start = Instant::now();
        let plugin = PluginProcess::new(
            shell("while :; do :; done")
                .with_deadline(Duration::from_millis(50))
                .unwrap_or_else(|error| panic!("{error}")),
        );
        assert!(matches!(
            plugin.invoke(b"").await,
            Err(PluginProcessError::TimedOut)
        ));
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn reports_non_zero_exit_without_output() {
        let plugin = PluginProcess::new(shell("exit 7"));
        assert!(matches!(
            plugin.invoke(b"").await,
            Err(PluginProcessError::ExitStatus(Some(7)))
        ));
    }

    #[test]
    fn rejects_relative_missing_and_non_executable_paths() {
        assert!(PluginProcessConfig::new("bin/sh").is_err());
        assert!(PluginProcessConfig::new("/does/not/exist").is_err());
        assert!(PluginProcessConfig::new("/etc/hosts").is_err());
    }

    #[cfg(feature = "tools")]
    #[tokio::test]
    async fn process_tool_handler_round_trips_json() {
        use crate::tools::{ToolExecutionContext, ToolHandler};

        let handler = ProcessToolHandler::new(PluginProcess::new(shell(
            "IFS= read -r line; printf '%s' \"$line\"",
        )));
        let context = ToolExecutionContext {
            principal_id: "principal".to_owned(),
            tenant_id: Some("tenant".to_owned()),
            service_id: "service".to_owned(),
            idempotency_key: None,
            cancellation: tokio_util::sync::CancellationToken::new(),
        };
        let value = handler
            .execute(context, serde_json::json!({"value": 7}))
            .await
            .unwrap_or_else(|error| panic!("{error:?}"));
        assert_eq!(value, serde_json::json!({"value": 7}));
    }
}
