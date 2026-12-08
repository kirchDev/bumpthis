use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use wasmi::{Config, Engine, Linker, Module, Store, StoreLimitsBuilder};

const DOCUMENT: usize = 1024 * 1024;

#[derive(Deserialize)]
struct Answer<T> {
    protocol: u32,
    output: T,
}

pub(super) fn run<T: DeserializeOwned>(
    module: &[u8],
    input: &Value,
) -> Result<T, Box<dyn std::error::Error>> {
    if module.len() > 8 * DOCUMENT {
        return Err("WebAssembly module exceeds 8 MiB".into());
    }
    let input = serde_json::to_vec(&json!({"protocol":1,"input":input}))?;
    if input.len() > DOCUMENT {
        return Err("input exceeds 1 MiB".into());
    }
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, module)?;
    if module.imports().next().is_some() {
        return Err("WebAssembly imports are forbidden".into());
    }
    let limits = StoreLimitsBuilder::new()
        .memory_size(16 * DOCUMENT)
        .memories(1)
        .tables(1)
        .table_elements(16384)
        .trap_on_grow_failure(true)
        .build();
    let mut store = Store::new(&engine, limits);
    store.limiter(|limits| limits);
    store.set_fuel(10_000_000)?;
    let instance = Linker::new(&engine).instantiate_and_start(&mut store, &module)?;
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
