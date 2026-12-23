//! Capability-free WebAssembly plugin sandbox.
//!
//! The plugin runs inside `wasmi` with **no host imports**: it has no
//! filesystem, network, environment, clock, or process access unless an
//! application explicitly links such functions (this type never does). Memory
//! is bounded by a store limiter and CPU by fuel, so a hostile module fails
//! closed on runaway loops or allocation.
//!
//! ABI: the module exports `memory`, `alloc(len) -> ptr`, `run(ptr, len) -> out`,
//! and `output_len() -> len`. Input and output are copied through the sandboxed
//! linear memory only.

use std::time::Duration;

use thiserror::Error;
use wasmi::{Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder};

/// Fail-closed sandbox errors with no module-controlled text.
#[derive(Debug, Error)]
pub enum WasmPluginError {
    #[error("WebAssembly plugin configuration is invalid")]
    /// Memory, fuel, IO, or deadline bounds are invalid.
    InvalidConfiguration,
    #[error("WebAssembly plugin module is invalid")]
    /// The bytes are not a valid WebAssembly module.
    InvalidModule,
    #[error("WebAssembly plugin request exceeds its configured limit")]
    /// Input exceeds the configured request limit.
    RequestTooLarge,
    #[error("WebAssembly plugin response exceeds its configured limit")]
    /// Plugin output exceeds the configured response limit.
    ResponseTooLarge,
    #[error("WebAssembly plugin exceeded its CPU or memory limit")]
    /// A trap occurred, including out-of-fuel or memory-limit breaches.
    LimitExceeded,
    #[error("WebAssembly plugin execution failed")]
    /// A required export is missing or the module could not be instantiated.
    ExecutionFailed,
}

/// Resource ceilings for one sandboxed plugin.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WasmPluginConfig {
    max_memory_bytes: usize,
    fuel: u64,
    max_request_bytes: usize,
    max_response_bytes: usize,
    deadline: Duration,
}

impl Default for WasmPluginConfig {
    fn default() -> Self {
        Self {
            max_memory_bytes: 16 * 1024 * 1024,
            fuel: 10_000_000,
            max_request_bytes: 1024 * 1024,
            max_response_bytes: 1024 * 1024,
            deadline: Duration::from_secs(10),
        }
    }
}

impl WasmPluginConfig {
    const MAX_MEMORY_BYTES: usize = 256 * 1024 * 1024;
    const MAX_FUEL: u64 = 1_000_000_000;
    const MAX_IO_BYTES: usize = 16 * 1024 * 1024;

    /// Sets explicit memory, CPU-fuel, and IO ceilings.
    pub fn with_limits(
        mut self,
        max_memory_bytes: usize,
        fuel: u64,
        max_request_bytes: usize,
        max_response_bytes: usize,
    ) -> Result<Self, WasmPluginError> {
        if max_memory_bytes == 0
            || max_memory_bytes > Self::MAX_MEMORY_BYTES
            || fuel == 0
            || fuel > Self::MAX_FUEL
            || max_request_bytes == 0
            || max_request_bytes > Self::MAX_IO_BYTES
            || max_response_bytes == 0
            || max_response_bytes > Self::MAX_IO_BYTES
        {
            return Err(WasmPluginError::InvalidConfiguration);
        }
        self.max_memory_bytes = max_memory_bytes;
        self.fuel = fuel;
        self.max_request_bytes = max_request_bytes;
        self.max_response_bytes = max_response_bytes;
        Ok(self)
    }

    /// Wall-clock budget for callers that also supervise the invocation. The
    /// sandbox itself bounds CPU with fuel.
    /// Sets the caller-supervised wall-clock budget.
    pub fn with_deadline(mut self, deadline: Duration) -> Result<Self, WasmPluginError> {
        if deadline.is_zero() || deadline > Duration::from_secs(120) {
            return Err(WasmPluginError::InvalidConfiguration);
        }
        self.deadline = deadline;
        Ok(self)
    }

    /// Configured wall-clock budget.
    pub fn deadline(&self) -> Duration {
        self.deadline
    }
}

/// One compiled, import-free plugin module.
pub struct WasmPlugin {
    engine: Engine,
    module: Module,
    config: WasmPluginConfig,
}

impl WasmPlugin {
    /// Compiles a module with fuel metering enabled. Compilation does not grant
    /// any capability.
    pub fn new(wasm: &[u8], config: WasmPluginConfig) -> Result<Self, WasmPluginError> {
        let mut engine_config = Config::default();
        engine_config.consume_fuel(true);
        let engine = Engine::new(&engine_config);
        let module = Module::new(&engine, wasm).map_err(|_| WasmPluginError::InvalidModule)?;
        Ok(Self {
            engine,
            module,
            config,
        })
    }

    /// Runs one bounded invocation. Any trap, missing export, out-of-fuel, or
    /// memory-limit breach returns an error instead of partial output.
    pub fn invoke(&self, input: &[u8]) -> Result<Vec<u8>, WasmPluginError> {
        if input.len() > self.config.max_request_bytes {
            return Err(WasmPluginError::RequestTooLarge);
        }
        let limits: StoreLimits = StoreLimitsBuilder::new()
            .memory_size(self.config.max_memory_bytes)
            .build();
        let mut store = Store::new(&self.engine, limits);
        store.limiter(|limits| limits);
        store
            .add_fuel(self.config.fuel)
            .map_err(|_| WasmPluginError::InvalidConfiguration)?;
        let linker = Linker::new(&self.engine);
        let instance = linker
            .instantiate(&mut store, &self.module)
            .map_err(|_| WasmPluginError::ExecutionFailed)?
            .start(&mut store)
            .map_err(|_| WasmPluginError::ExecutionFailed)?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or(WasmPluginError::ExecutionFailed)?;
        let alloc = instance
            .get_typed_func::<i32, i32>(&store, "alloc")
            .map_err(|_| WasmPluginError::ExecutionFailed)?;
        let run = instance
            .get_typed_func::<(i32, i32), i32>(&store, "run")
            .map_err(|_| WasmPluginError::ExecutionFailed)?;
        let output_len = instance
            .get_typed_func::<(), i32>(&store, "output_len")
            .map_err(|_| WasmPluginError::ExecutionFailed)?;

        let length = i32::try_from(input.len()).map_err(|_| WasmPluginError::RequestTooLarge)?;
        let input_ptr = alloc
            .call(&mut store, length)
            .map_err(|_| WasmPluginError::LimitExceeded)?;
        memory
            .write(&mut store, input_ptr as usize, input)
            .map_err(|_| WasmPluginError::ExecutionFailed)?;
        let output_ptr = run
            .call(&mut store, (input_ptr, length))
            .map_err(|_| WasmPluginError::LimitExceeded)?;
        let length = output_len
            .call(&mut store, ())
            .map_err(|_| WasmPluginError::LimitExceeded)?;
        let length = usize::try_from(length).map_err(|_| WasmPluginError::ResponseTooLarge)?;
        if length > self.config.max_response_bytes {
            return Err(WasmPluginError::ResponseTooLarge);
        }
        let mut output = vec![0; length];
        memory
            .read(&store, output_ptr as usize, &mut output)
            .map_err(|_| WasmPluginError::ExecutionFailed)?;
        Ok(output)
    }
}

impl std::fmt::Debug for WasmPlugin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WasmPlugin")
            .field("fuel", &self.config.fuel)
            .field("max_memory_bytes", &self.config.max_memory_bytes)
            .finish()
    }
}

#[cfg(feature = "tools")]
pub use tool_handler::WasmToolHandler;

#[cfg(feature = "tools")]
mod tool_handler {
    use serde_json::Value;

    use super::{WasmPlugin, WasmPluginError};
    use crate::tools::{ToolError, ToolExecutionContext, ToolHandler};

    /// Tool handler backed by the capability-free WebAssembly sandbox.
    pub struct WasmToolHandler {
        plugin: WasmPlugin,
    }

    impl WasmToolHandler {
        /// Wraps one compiled sandboxed plugin as a tool handler.
        pub fn new(plugin: WasmPlugin) -> Self {
            Self { plugin }
        }
    }

    #[async_trait::async_trait]
    impl ToolHandler for WasmToolHandler {
        async fn execute(
            &self,
            _context: ToolExecutionContext,
            arguments: Value,
        ) -> Result<Value, ToolError> {
            let request =
                serde_json::to_vec(&arguments).map_err(|_| ToolError::SerializationFailed)?;
            let response = self.plugin.invoke(&request).map_err(|error| match error {
                WasmPluginError::ResponseTooLarge => ToolError::ResultTooLarge,
                WasmPluginError::RequestTooLarge => ToolError::InvalidArguments,
                _ => ToolError::ExecutionFailed,
            })?;
            serde_json::from_slice(&response).map_err(|_| ToolError::InvalidResult)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ECHO: &str = r#"
(module
  (memory (export "memory") 1)
  (global $next (mut i32) (i32.const 1024))
  (global $out_len (mut i32) (i32.const 0))
  (func (export "alloc") (param $len i32) (result i32)
    (local $ptr i32)
    global.get $next
    local.tee $ptr
    local.get $len
    i32.add
    global.set $next
    local.get $ptr)
  (func (export "run") (param $ptr i32) (param $len i32) (result i32)
    local.get $len
    global.set $out_len
    i32.const 8192
    local.get $ptr
    local.get $len
    memory.copy
    i32.const 8192)
  (func (export "output_len") (result i32)
    global.get $out_len))
"#;

    const SPIN: &str = r#"
(module
  (memory (export "memory") 1)
  (func (export "alloc") (param i32) (result i32) i32.const 0)
  (func (export "run") (param i32 i32) (result i32)
    (loop $forever (br $forever))
    i32.const 0)
  (func (export "output_len") (result i32) i32.const 0))
"#;

    const MEMORY_BOMB: &str = r#"
(module
  (memory (export "memory") 1)
  (func (export "alloc") (param i32) (result i32) i32.const 0)
  (func (export "run") (param i32 i32) (result i32)
    i32.const 100000
    memory.grow
    i32.const 65536
    i32.mul
    i32.const 1
    i32.store
    i32.const 0)
  (func (export "output_len") (result i32) i32.const 0))
"#;

    const WASI_IMPORT: &str = r#"
(module
  (import "wasi_snapshot_preview1" "fd_write"
    (func (param i32 i32 i32 i32) (result i32))))
"#;

    fn compile(source: &str) -> Result<WasmPlugin, WasmPluginError> {
        let bytes = wat::parse_str(source).map_err(|_| WasmPluginError::InvalidModule)?;
        WasmPlugin::new(&bytes, WasmPluginConfig::default())
    }

    #[test]
    fn round_trips_bounded_io_through_sandboxed_memory() -> Result<(), WasmPluginError> {
        let plugin = compile(ECHO)?;
        assert_eq!(plugin.invoke(b"hello")?, b"hello");
        Ok(())
    }

    #[test]
    fn rejects_host_capability_imports() {
        let plugin = compile(WASI_IMPORT).unwrap_or_else(|error| panic!("{error}"));
        assert!(matches!(
            plugin.invoke(b""),
            Err(WasmPluginError::ExecutionFailed)
        ));
    }

    #[test]
    fn fuel_stops_an_infinite_loop() {
        let plugin = compile(SPIN).unwrap_or_else(|error| panic!("{error}"));
        assert!(matches!(
            plugin.invoke(b""),
            Err(WasmPluginError::LimitExceeded)
        ));
    }

    #[test]
    fn memory_growth_is_capped_by_the_store_limiter() {
        let plugin = compile(MEMORY_BOMB).unwrap_or_else(|error| panic!("{error}"));
        assert!(matches!(
            plugin.invoke(b""),
            Err(WasmPluginError::LimitExceeded)
        ));
    }

    #[test]
    fn io_limits_are_enforced() {
        let small = WasmPluginConfig::default()
            .with_limits(1024 * 1024, 1_000_000, 8, 4)
            .unwrap_or_else(|error| panic!("{error}"));
        let bounded = WasmPlugin::new(
            &wat::parse_str(ECHO).unwrap_or_else(|error| panic!("{error}")),
            small,
        )
        .unwrap_or_else(|error| panic!("{error}"));
        assert!(matches!(
            bounded.invoke(b"123456789"),
            Err(WasmPluginError::RequestTooLarge)
        ));
        let result = bounded.invoke(b"longer");
        assert!(
            matches!(result, Err(WasmPluginError::ResponseTooLarge)),
            "{result:?}"
        );
    }
}
