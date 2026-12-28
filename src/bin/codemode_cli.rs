//! **GlyphForge Code Mode CLI & 1-Tool MCP Bridge** (`glyphforge-codemode`).
//!
//! Supports both Cloudflare Code Mode patterns in a single zero-dependency Rust binary:
//! 1. **Direct CLI (Zero MCP)**:
//!    - `glyphforge-codemode --sdk`                     -> prints compact `glyphforge.d.ts`
//!    - `glyphforge-codemode --script pipeline.gf --json` -> executes file atomically, outputs JSON
//!    - `glyphforge-codemode -e 'audit()' --json`       -> executes inline script
//!    - `cat pipeline.gf | glyphforge-codemode --json`  -> executes piped stdin
//! 2. **1-Tool MCP Bridge (`--mcp`)** (Cloudflare Code Mode over MCP):
//!    - Exposes **one** MCP tool (`codemode_execute`) over stdio JSON-RPC 2.0 instead of 45+
//!      granular tools, embedding the typed `glyphforge.d.ts` SDK in its schema description.

use std::env;
use std::fs;
use std::io::{self, BufRead, Read, Write};

use glyphforge::codemode::{execute_script, typescript_sdk_declaration};
use glyphforge::opentype::seed_demo_project;

fn print_usage() {
    eprintln!(
        "GlyphForge Code Mode CLI — Craft type. Shape identity.\n\
         Usage:\n\
           glyphforge-codemode --sdk        (every command with its types)\n\
           glyphforge-codemode --actions    (every action as Markdown)\n\
           glyphforge-codemode --script <file> [--json]\n\
           glyphforge-codemode -e <inline_script> [--json]\n\
           cat script.gf | glyphforge-codemode [--json]\n\
           glyphforge-codemode --mcp   (MCP server over stdio with one tool)"
    );
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// Extract a JSON string value for a given key (minimal zero-dep parser for stdio JSON-RPC).
fn extract_json_string(line: &str, key: &str) -> Option<String> {
    let needle = format!("\"{}\"", key);
    let idx = line.find(&needle)?;
    let rest = &line[idx + needle.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    if !after.starts_with('"') {
        return None;
    }
    let mut chars = after[1..].chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(esc) = chars.next() {
                match esc {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'u' => {
                        // \uXXXX, with surrogate pairs for characters above U+FFFF.
                        let mut unit = || u32::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).ok();
                        let mut cp = unit()?;
                        if (0xD800..0xDC00).contains(&cp) {
                            chars.nth(1);
                            let mut low = || u32::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).ok();
                            cp = 0x10000 + ((cp - 0xD800) << 10) + (low()?.wrapping_sub(0xDC00) & 0x3FF);
                        }
                        out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                    }
                    other => out.push(other),
                }
            }
        } else if c == '"' {
            return Some(out);
        } else {
            out.push(c);
        }
    }
    None
}

/// Extract the numeric or string `"id"` field verbatim from a JSON-RPC request.
fn extract_json_id(line: &str) -> String {
    if let Some(idx) = line.find("\"id\"") {
        let rest = &line[idx + 4..];
        if let Some(colon) = rest.find(':') {
            let after = rest[colon + 1..].trim_start();
            let end = after
                .find(|c: char| c == ',' || c == '}' || c.is_whitespace())
                .unwrap_or(after.len());
            let tok = after[..end].trim();
            if !tok.is_empty() {
                return tok.to_string();
            }
        }
    }
    "null".to_string()
}

/// Run the 1-tool Cloudflare-style MCP stdio bridge (`codemode_execute`).
fn handle_mcp_line(project: &mut glyphforge::model::FontProject, trimmed: &str) -> Option<String> {
    if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return Some(
            "{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32700,\"message\":\"Parse error\"}}"
                .to_string(),
        );
    }
    let Some(method) = extract_json_string(trimmed, "method") else {
        let id = extract_json_id(trimmed);
        return Some(format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":-32600,\"message\":\"Invalid Request: missing method\"}}}}",
            id
        ));
    };
    let id = extract_json_id(trimmed);

    let response = match method.as_str() {
        "initialize" => format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"protocolVersion\":\"2024-11-05\",\"capabilities\":{{\"tools\":{{}}}},\"serverInfo\":{{\"name\":\"glyphforge-codemode\",\"version\":\"0.1.0\"}}}}}}",
            id
        ),
        "notifications/initialized" => return None,
        "ping" => format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{}}}}", id),
        "tools/list" => {
            let desc = format!(
                "Execute a multi-step GlyphForge Code Mode script atomically in pure Rust (0 per-glyph round-trips, full undo rollback on error). SDK:\\n{}",
                typescript_sdk_declaration()
            );
            format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"tools\":[{{\"name\":\"codemode_execute\",\"description\":\"{}\",\"inputSchema\":{{\"type\":\"object\",\"properties\":{{\"script\":{{\"type\":\"string\",\"description\":\"GlyphForge Code Mode script\"}}}},\"required\":[\"script\"]}}}}]}}}}",
                id,
                escape_json(&desc)
            )
        }
        "tools/call" => {
            let tool_name = extract_json_string(trimmed, "name").unwrap_or_default();
            if tool_name != "codemode_execute" {
                format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":-32602,\"message\":\"Unknown tool: {}\"}}}}",
                    id,
                    escape_json(&tool_name)
                )
            } else if let Some(script) = extract_json_string(trimmed, "script") {
                let rep = execute_script(project, &script);
                let json_body = rep.to_json();
                format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{}\"}}],\"isError\":{}}}}}",
                    id,
                    escape_json(&json_body),
                    !rep.ok
                )
            } else {
                format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":-32602,\"message\":\"Missing required string parameter: script\"}}}}",
                    id
                )
            }
        }
        _ => format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":-32601,\"message\":\"Method not found: {}\"}}}}",
            id,
            escape_json(&method)
        ),
    };
    Some(response)
}

fn run_mcp_bridge() {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    let mut project = seed_demo_project();

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(response) = handle_mcp_line(&mut project, trimmed) {
            let _ = writeln!(stdout, "{}", response);
            let _ = stdout.flush();
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut script_path: Option<String> = None;
    let mut inline_script: Option<String> = None;
    let mut json_out = true;
    let mut i = 0usize;

    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                print_usage();
                return;
            }
            "--actions" => {
                print!("{}", glyphforge::actions::markdown());
                return;
            }
            "--sdk" => {
                println!("{}", typescript_sdk_declaration());
                return;
            }
            "--mcp" => {
                run_mcp_bridge();
                return;
            }
            "--script" | "-f" => {
                if let Some(p) = args.get(i + 1) {
                    script_path = Some(p.clone());
                    i += 2;
                    continue;
                }
            }
            "-e" | "--eval" => {
                if let Some(code) = args.get(i + 1) {
                    inline_script = Some(code.clone());
                    i += 2;
                    continue;
                }
            }
            "--json" => {
                json_out = true;
            }
            "--text" => {
                json_out = false;
            }
            _ => {}
        }
        i += 1;
    }

    let script = if let Some(code) = inline_script {
        code
    } else if let Some(path) = script_path {
        match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{{\"ok\": false, \"error\": \"Failed to read {}: {}\"}}", path, e);
                std::process::exit(1);
            }
        }
    } else {
        let mut buf = String::new();
        if io::stdin().read_to_string(&mut buf).is_err() || buf.trim().is_empty() {
            print_usage();
            std::process::exit(2);
        }
        buf
    };

    let mut project = seed_demo_project();
    let report = execute_script(&mut project, &script);
    if json_out {
        println!("{}", report.to_json());
    } else {
        println!(
            "Code Mode {}: {} ops, {} glyphs touched, {:.2} us (saved {} MCP round-trips)",
            if report.ok { "OK" } else { "ROLLED_BACK" },
            report.ops_executed,
            report.glyphs_touched,
            report.elapsed_us,
            report.mcp_roundtrips_saved
        );
        for l in &report.logs {
            println!("  - {}", l);
        }
    }
    if !report.ok {
        if let (false, Some(e)) = (json_out, &report.error) {
            eprintln!("Error: {}\nNothing was changed.", e);
        }
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_validates_json_tool_name_and_script() {
        let mut proj = seed_demo_project();
        let bad_json = handle_mcp_line(&mut proj, "not json").unwrap();
        assert!(bad_json.contains("-32700"), "{bad_json}");

        let bad_tool = handle_mcp_line(
            &mut proj,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"bogus","arguments":{}}}"#,
        )
        .unwrap();
        assert!(bad_tool.contains("-32602") && bad_tool.contains("Unknown tool: bogus"), "{bad_tool}");

        let no_script = handle_mcp_line(
            &mut proj,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"codemode_execute","arguments":{}}}"#,
        )
        .unwrap();
        assert!(no_script.contains("-32602") && no_script.contains("script"), "{no_script}");

        let ok = handle_mcp_line(
            &mut proj,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"codemode_execute","arguments":{"script":"check()"}}}"#,
        )
        .unwrap();
        assert!(ok.contains(r#""isError":false"#), "{ok}");
    }
}
