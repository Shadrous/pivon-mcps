use crate::protocol::{
    error_codes, JsonRpcRequest, JsonRpcResponse, McpToolCallResult, McpToolInfo, ServerInfo,
    PROTOCOL_VERSION,
};
use anyhow::Result;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, BufWriter, Write};

/// Handler implemented by an MCP server to expose tools over stdio JSON-RPC 2.0.
pub trait ToolHandler {
    /// Return the list of tools advertised by `tools/list`.
    fn tools(&self) -> Vec<McpToolInfo>;

    /// Execute a tool by name with JSON arguments.
    ///
    /// Return `Err((code, message))` for protocol-level errors such as an unknown tool name,
    /// or `Ok(McpToolCallResult::error(...))` for tool-level failures.
    fn call(&self, name: &str, arguments: Value) -> std::result::Result<McpToolCallResult, (i64, String)>;
}

/// Run the stdio JSON-RPC 2.0 MCP server loop on stdin/stdout until EOF.
pub fn run_stdio_server(server_info: ServerInfo, handler: &dyn ToolHandler) -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = BufReader::new(stdin.lock());
    let writer = BufWriter::new(stdout.lock());
    serve_io(server_info, handler, reader, writer)
}

/// Run the JSON-RPC 2.0 MCP server loop over arbitrary `BufRead` / `Write` streams.
pub fn serve_io<R: BufRead, W: Write>(
    server_info: ServerInfo,
    handler: &dyn ToolHandler,
    mut reader: R,
    mut writer: W,
) -> Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        let bytes_read = reader.read_line(&mut line)?;
        if bytes_read == 0 {
            // Clean EOF shutdown.
            break;
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(resp) = handle_line(trimmed, &server_info, handler) {
            serde_json::to_writer(&mut writer, &resp)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }
    Ok(())
}

fn handle_line(
    line: &str,
    server_info: &ServerInfo,
    handler: &dyn ToolHandler,
) -> Option<JsonRpcResponse> {
    let req: JsonRpcRequest = match serde_json::from_str(line) {
        Ok(r) => r,
        Err(e) => {
            return Some(JsonRpcResponse::err(
                Value::Null,
                error_codes::PARSE_ERROR,
                format!("Parse error: {}", e),
            ));
        }
    };

    let is_notification = req.id.is_none();
    let id = req.id.unwrap_or(Value::Null);

    if req.jsonrpc.as_deref() != Some("2.0") {
        if is_notification {
            return None;
        }
        return Some(JsonRpcResponse::err(
            id,
            error_codes::INVALID_REQUEST,
            "Invalid Request: 'jsonrpc' must be '2.0'.",
        ));
    }

    let Some(method) = req.method.as_deref() else {
        if is_notification {
            return None;
        }
        return Some(JsonRpcResponse::err(
            id,
            error_codes::INVALID_REQUEST,
            "Invalid Request: missing 'method'.",
        ));
    };

    // Notifications never produce a response.
    if is_notification {
        return None;
    }

    let resp = match method {
        "initialize" => JsonRpcResponse::ok(
            id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": server_info.name,
                    "version": server_info.version,
                }
            }),
        ),
        "ping" => JsonRpcResponse::ok(id, json!({})),
        "tools/list" => JsonRpcResponse::ok(
            id,
            json!({
                "tools": handler.tools()
            }),
        ),
        "tools/call" => handle_tools_call(id, req.params, handler),
        other => JsonRpcResponse::err(
            id,
            error_codes::METHOD_NOT_FOUND,
            format!("Method not found: {}", other),
        ),
    };

    Some(resp)
}

fn handle_tools_call(
    id: Value,
    params: Option<Value>,
    handler: &dyn ToolHandler,
) -> JsonRpcResponse {
    let Some(params_val) = params else {
        return JsonRpcResponse::err(
            id,
            error_codes::INVALID_PARAMS,
            "Missing 'params' for tools/call.",
        );
    };

    let Some(name) = params_val.get("name").and_then(|v| v.as_str()) else {
        return JsonRpcResponse::err(
            id,
            error_codes::INVALID_PARAMS,
            "Missing string 'name' in tools/call params.",
        );
    };

    let arguments = params_val
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    match handler.call(name, arguments) {
        Ok(result) => match serde_json::to_value(result) {
            Ok(val) => JsonRpcResponse::ok(id, val),
            Err(e) => JsonRpcResponse::err(
                id,
                error_codes::INTERNAL_ERROR,
                format!("Failed to serialize tool result: {}", e),
            ),
        },
        Err((code, msg)) => JsonRpcResponse::err(id, code, msg),
    }
}
