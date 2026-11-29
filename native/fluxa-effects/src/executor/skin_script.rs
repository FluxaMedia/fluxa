use serde_json::Value;

#[cfg(not(target_arch = "wasm32"))]
mod runner;
#[cfg(not(target_arch = "wasm32"))]
pub use runner::run_skin_script;

#[derive(Clone, Debug, Default)]
pub struct SkinHost {
    pub settings: Value,
    pub storage: serde_json::Map<String, Value>,
    pub state: Value,
    pub storage_limit: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScriptRequest {
    pub name: String,
    pub args: Value,
}

#[derive(Clone, Debug, Default)]
pub struct SkinOutcome {
    pub value: Value,
    pub stored: serde_json::Map<String, Value>,
    pub removed: Vec<String>,
    pub requests: Vec<ScriptRequest>,
}

#[cfg(target_arch = "wasm32")]
pub fn run_skin_script(
    _source: &str,
    _id: &str,
    _method: &str,
    _hosts: &[String],
    _trusted: Vec<String>,
    _args: Vec<Value>,
    _host: &SkinHost,
) -> Result<SkinOutcome, String> {
    Err("skin scripts are not supported in the browser".to_owned())
}
