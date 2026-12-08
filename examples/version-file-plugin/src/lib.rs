//! A version file consisting of "edition " followed by the version.
use serde_json::{Value, json};

#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0; len].into_boxed_slice()).cast()
}

/// # Safety
/// The host supplies the buffer returned by alloc and its original length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn run(ptr: *const u8, len: usize) -> u64 {
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    let request: Value = serde_json::from_slice(bytes).unwrap();
    assert_eq!(request["protocol"], 1);
    let input = &request["input"];
    let content = input["content"].as_str().unwrap();
    let version = content.strip_prefix("edition ").unwrap().trim_end();
    let output = match input["operation"].as_str().unwrap() {
        "read" => json!({"version": version}),
        "update" => {
            let suffix = &content["edition ".len() + version.len()..];
            let next = input["new_version"].as_str().unwrap();
            json!({"content": format!("edition {next}{suffix}")})
        }
        _ => panic!("unknown operation"),
    };
    let answer = serde_json::to_vec(&json!({"protocol": 1, "output": output})).unwrap();
    let len = answer.len() as u64;
    let start = Box::into_raw(answer.into_boxed_slice()).cast::<u8>() as u64;
    (start << 32) | len
}
