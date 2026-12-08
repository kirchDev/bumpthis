use super::error;
use bumpthis_core::Diagnostic;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use wasmi::{Config, Engine, Linker, Module, Store, StoreLimitsBuilder};

const DOCUMENT: usize = 1024 * 1024;

#[derive(Deserialize)]
struct Answer<T> {
    protocol: u32,
    output: T,
}

#[derive(Serialize)]
struct Request<'a> {
    protocol: u32,
    input: &'a Value,
}

/// A verified module compiled once for one operation at one configuration revision.
#[derive(Debug)]
pub struct WasmPlugin {
    name: String,
    module: Module,
}

impl WasmPlugin {
    pub(super) fn compile(name: &str, bytes: &[u8]) -> Result<Self, Diagnostic> {
        if bytes.len() > 8 * DOCUMENT {
            return Err(error(name, "WebAssembly module exceeds 8 MiB"));
        }
        let mut config = Config::default();
        config.consume_fuel(true);
        config.compilation_mode(wasmi::CompilationMode::Eager);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, bytes).map_err(|e| error(name, e))?;
        if module.imports().next().is_some() {
            return Err(error(name, "WebAssembly imports are forbidden"));
        }
        Ok(Self {
            name: name.into(),
            module,
        })
    }

    /// Call the compiled module in a fresh store with fresh memory and fuel.
    pub fn call<T: DeserializeOwned>(&self, input: &Value) -> Result<T, Diagnostic> {
        self.execute(input).map_err(|e| error(&self.name, e))
    }

    fn execute<T: DeserializeOwned>(&self, input: &Value) -> Result<T, Box<dyn std::error::Error>> {
        let input = serde_json::to_vec(&Request { protocol: 1, input })?;
        if input.len() > DOCUMENT {
            return Err("input exceeds 1 MiB".into());
        }
        let engine = self.module.engine();
        let limits = StoreLimitsBuilder::new()
            .memory_size(16 * DOCUMENT)
            .memories(1)
            .tables(1)
            .table_elements(16384)
            .trap_on_grow_failure(true)
            .build();
        let mut store = Store::new(engine, limits);
        store.limiter(|limits| limits);
        // Budget for startup plus parsing and rewriting the request.
        let fuel = 5_000_000 + 250 * input.len() as u64;
        store.set_fuel(fuel)?;
        let instance = Linker::new(engine).instantiate_and_start(&mut store, &self.module)?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or("missing exported memory")?;
        let alloc = instance.get_typed_func::<i32, i32>(&store, "alloc")?;
        let run = instance.get_typed_func::<(i32, i32), i64>(&store, "run")?;
        let len = input.len() as i32;
        let ptr = alloc.call(&mut store, len)?;
        memory.write(&mut store, ptr as u32 as usize, &input)?;
        let span = run.call(&mut store, (ptr, len))? as u64;
        let start = (span >> 32) as usize;
        let len = span as u32 as usize;
        if len > DOCUMENT {
            return Err("output exceeds 1 MiB".into());
        }
        let bytes = memory
            .data(&store)
            .get(start..start.checked_add(len).ok_or("invalid output pointer")?)
            .ok_or("output outside memory")?;
        let answer: Answer<T> = serde_json::from_slice(bytes)?;
        if answer.protocol != 1 {
            return Err("unsupported protocol version".into());
        }
        Ok(answer.output)
    }
}
