use crate::limits::{check_file_size, read_bounded, truncate_utf8};
use crate::path_policy::PathPolicy;
use crate::protocol::{error_codes, McpToolCallResult, McpToolInfo, ServerInfo, PROTOCOL_VERSION};
use crate::server::{serve_io, ToolHandler};
use serde_json::{json, Value};
use std::fs;
use std::io::Cursor;
use tempfile::TempDir;

struct EchoHandler;

impl ToolHandler for EchoHandler {
    fn tools(&self) -> Vec<McpToolInfo> {
        vec![McpToolInfo {
            name: "echo".to_string(),
            description: "Echo input text".to_string(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "text": { "type": "string" }
                },
                "required": ["text"]
            }),
        }]
    }

    fn call(
        &self,
        name: &str,
        arguments: Value,
    ) -> std::result::Result<McpToolCallResult, (i64, String)> {
        if name != "echo" {
            return Err((error_codes::INVALID_PARAMS, format!("Unknown tool: {}", name)));
        }
        let text = arguments
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        Ok(McpToolCallResult::text(text))
    }
}

#[test]
fn path_policy_allows_inside_root_and_blocks_traversal() {
    let dir = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let inside_file = dir.path().join("docs/report.txt");
    fs::create_dir_all(inside_file.parent().unwrap()).unwrap();
    fs::write(&inside_file, "hello").unwrap();

    let outside_file = outside.path().join("secret.txt");
    fs::write(&outside_file, "outside").unwrap();

    let policy = PathPolicy::new(dir.path().to_path_buf(), true);
    let resolved = policy.resolve_read("docs/report.txt").unwrap();
    assert_eq!(resolved, fs::canonicalize(&inside_file).unwrap());

    let err = policy
        .resolve_read(&format!("../{}", outside_file.file_name().unwrap().to_string_lossy()))
        .unwrap_err();
    assert!(err.to_string().contains("outside the allowed root"));

    let err_abs = policy.resolve_read(outside_file.to_str().unwrap()).unwrap_err();
    assert!(err_abs.to_string().contains("outside the allowed root"));
}

#[cfg(unix)]
#[test]
fn path_policy_blocks_symlink_escape_when_confined() {
    use std::os::unix::fs::symlink;

    let root = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let outside_file = outside.path().join("outside.txt");
    fs::write(&outside_file, "nope").unwrap();

    let escape_link = root.path().join("escape.txt");
    symlink(&outside_file, &escape_link).unwrap();

    let inside_target = root.path().join("real.txt");
    fs::write(&inside_target, "ok").unwrap();
    let ok_link = root.path().join("ok.txt");
    symlink(&inside_target, &ok_link).unwrap();

    let confined = PathPolicy::new(root.path().to_path_buf(), true);
    assert!(confined.resolve_read("escape.txt").is_err());
    assert!(confined.resolve_read("ok.txt").is_ok());

    let unconfined = PathPolicy::new(root.path().to_path_buf(), false);
    assert!(unconfined.resolve_read("escape.txt").is_ok());
}

#[test]
fn path_policy_always_blocks_secrets_even_unconfined() {
    let root = TempDir::new().unwrap();
    let secret_paths = [
        ".env",
        ".env.production",
        ".ssh/id_rsa",
        ".ssh/config",
        "certs/private.pem",
        "certs/server.key",
        "keys/id_ed25519",
        "auth/login.keychain-db",
    ];

    for rel in secret_paths {
        let p = root.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, "SECRET").unwrap();
    }

    for confine in [true, false] {
        let policy = PathPolicy::new(root.path().to_path_buf(), confine);
        for rel in secret_paths {
            let err = policy.resolve_read(rel).unwrap_err();
            assert!(
                err.to_string().contains("protected secret file"),
                "Expected secret block for {} (confine={}), got: {}",
                rel,
                confine,
                err
            );
        }
    }
}

#[test]
fn path_policy_rejects_empty_nul_and_device_paths() {
    let root = TempDir::new().unwrap();
    let policy = PathPolicy::new(root.path().to_path_buf(), true);
    assert!(policy.resolve_read("").is_err());
    assert!(policy.resolve_read("a\0b").is_err());
    assert!(policy.resolve_read("/dev/null").is_err());
    assert!(policy.resolve_read("\\\\server\\share\\file.txt").is_err());
}

#[test]
fn limits_check_file_size_and_read_bounded() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("data.bin");
    fs::write(&file, vec![b'a'; 1024]).unwrap();

    assert_eq!(check_file_size(&file, 1024).unwrap(), 1024);
    assert!(check_file_size(&file, 1023).is_err());
    assert!(check_file_size(dir.path(), 1024).is_err());

    let data = vec![42u8; 500];
    assert_eq!(
        read_bounded(Cursor::new(&data), 500, "test entry").unwrap().len(),
        500
    );
    let err = read_bounded(Cursor::new(&data), 499, "test entry").unwrap_err();
    assert!(err.to_string().contains("zip bomb"));
}

#[test]
fn truncate_utf8_respects_char_boundaries_and_appends_footer() {
    let text = "Merhaba dünya! 🚀 Çok güzel bir gün.";
    assert_eq!(truncate_utf8(text, 100, None), text);

    let truncated = truncate_utf8(text, 16, Some("use selector"));
    assert!(truncated.starts_with("Merhaba dünya!"));
    assert!(truncated.contains("[truncated — showing"));
    assert!(truncated.contains("use selector"));
}

#[test]
fn stdio_server_round_trip_and_error_codes() {
    let input = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"0.1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"echo","arguments":{"text":"hi"}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"missing","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"unknown/method"}"#,
        r#"{not valid json"#,
    ]
    .join("\n")
        + "\n";

    let mut output = Vec::new();
    let info = ServerInfo {
        name: "test-server".to_string(),
        version: "0.1.0".to_string(),
    };
    serve_io(info, &EchoHandler, Cursor::new(input.as_bytes()), &mut output).unwrap();

    let out_str = String::from_utf8(output).unwrap();
    let lines: Vec<Value> = out_str
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();

    // Notification produces no response, so 6 responses total.
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[0]["result"]["protocolVersion"], PROTOCOL_VERSION);
    assert_eq!(lines[1]["id"], 2);
    assert_eq!(lines[1]["result"]["tools"][0]["name"], "echo");
    assert_eq!(lines[2]["id"], 3);
    assert_eq!(lines[2]["result"]["content"][0]["text"], "hi");
    assert_eq!(lines[2]["result"]["isError"], false);
    assert_eq!(lines[3]["id"], 4);
    assert_eq!(lines[3]["error"]["code"], error_codes::INVALID_PARAMS);
    assert_eq!(lines[4]["id"], 5);
    assert_eq!(lines[4]["error"]["code"], error_codes::METHOD_NOT_FOUND);
    assert_eq!(lines[5]["id"], Value::Null);
    assert_eq!(lines[5]["error"]["code"], error_codes::PARSE_ERROR);
}
