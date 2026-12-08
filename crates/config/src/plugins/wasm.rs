use std::io::{self, Write};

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
struct Request<T> {
    protocol: u32,
    input: T,
}

struct RequestBuffer(Vec<u8>);

impl Write for RequestBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > DOCUMENT - self.0.len() {
            return Err(io::Error::other("input exceeds 1 MiB"));
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encode_request(input: &impl Serialize) -> Result<Vec<u8>, serde_json::Error> {
    let mut buffer = RequestBuffer(Vec::new());
    serde_json::to_writer(&mut buffer, &Request { protocol: 1, input })?;
    Ok(buffer.0)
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
        config.enforced_limits(wasmi::EnforcedLimits::strict());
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
        let input = encode_request(input)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Serializer;

    #[test]
    fn request_encoding_stops_when_the_envelope_exhausts_the_budget() {
        struct Tail;
        impl Serialize for Tail {
            fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("serialized past the limit"))
            }
        }

        let empty = br#"{"protocol":1,"input":""}"#.len();
        let exact = "x".repeat(DOCUMENT - empty);
        assert_eq!(encode_request(&exact).unwrap().len(), DOCUMENT);
        let err = encode_request(&(exact, Tail)).unwrap_err();
        assert_eq!(err.to_string(), "input exceeds 1 MiB");
    }
}
