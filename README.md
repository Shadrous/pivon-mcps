# pivon-mcps

First-party offline curated MCP servers for [Pivon](https://github.com/Shadrous/pivon).

## Crates

- `crates/mcp-kit` — Reusable stdio JSON-RPC 2.0 MCP server loop (`2024-11-05`), `PathPolicy` confinement + secret-file blocking, UTF-8 safe output truncation, and zip-bomb / file-size guards. Zero network dependencies.
- `crates/pivon-mcp-office` — Standalone offline binary (`pivon-mcp-office`) for inspecting, slice-reading, and searching `.pdf`, `.docx`, `.pptx`, `.xlsx`, `.xls`, and `.ods` files.

## CLI Usage

```sh
pivon-mcp-office --root /path/to/workspace --confine true
```

- `--root <dir>`: Allowed root directory (defaults to current working directory).
- `--confine <true|false>`: Confine reads to `--root` and block escaping symlinks/traversal (default `true`). Secret files (`.env*`, `.ssh`, private keys, keychains) are always blocked.

## Tools

1. `inspect_document(path)` — Format, file size, page/slide/sheet/section count, outline, and estimated character count.
2. `read_document_slice(path, selector?, max_chars?)` — Bounded slice reading (`pages:1-3`, `slides:1-5`, `sheet:Sales,rows:1-50`, `section:0`), default `max_chars` 6000, hard cap 12000, with pagination footer.
3. `search_document(path, query, max_matches?)` — Case-insensitive search with exact coordinates and concise snippets.

## Build & Test

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build -p pivon-mcp-office
```

## License

Licensed under the [Apache License 2.0](LICENSE).
