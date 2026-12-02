# zoekt-simple

An opinionated [Zoekt](https://github.com/sourcegraph/zoekt) deployment. One config file, one container.

- **YAML config** -- one file configures everything, with env var expansion and credential helpers
- **MCP server** -- built-in [Model Context Protocol](https://modelcontextprotocol.io/) endpoint for AI-powered code search
- **On-demand reindex** -- REST API to trigger reindexing without waiting for the next mirror cycle
- **CLI tools** -- `zoekt-search` (ripgrep-style output) and `zoekt-get-file`
- **Multi-host mirroring** -- GitHub, GitLab, Gitea, Gerrit, Bitbucket Server, Gitiles, and CGit

## Quick Start

```sh
docker run -d \
  -p 8000:8000 \
  -v zoekt_data:/data \
  -v ./config.yaml:/config.yaml:ro \
  ghcr.io/andrewrabert/zoekt-simple:latest
```

See `config.yaml.example` for all configuration options.

## Configuration

All configuration lives in a single YAML file. Set `ZOEKT_CONFIG` or pass `-config <path>`. See [`config.yaml.example`](config.yaml.example) for all options including server settings, indexer tuning, MCP instructions, and mirror entries for all supported code hosts.

## MCP Tools

**search** -- Search code across indexed repositories. Returns JSON with `total_matches`, `returned`, `truncated`, and `results`. Supports `output_mode` of `lines`, `files`, `repos`, or `repos_detail`.

In `lines` mode, `results` maps each `repo:path` to its matching lines keyed by line number, with consecutive lines merged into a `start-end` range. `context_lines` adds that many lines before and after each match to the same ranges. A match on line 10 with `context_lines` of 1:

```json
{"total_matches": 1, "returned": 1, "truncated": false,
 "results": {"github.com/myorg/myrepo:src/main.go": {"9-11": "// main starts the server.\nfunc main() {\n\tserve()"}}}
```

`repos_detail` returns each repository with its indexed branches, the commit each was indexed at, and the index time:

```json
{"total_matches": 1, "returned": 1, "truncated": false,
 "results": [{"name": "github.com/sourcegraph/zoekt",
              "branches": [{"name": "main", "version": "2fb345a6c2e5..."}],
              "latest_commit_date": "2026-04-01T09:00:00Z",
              "index_time": "2026-04-02T20:32:30Z"}]}
```

This lets a client cache results derived from a repository and later check whether anything could have changed by comparing one commit SHA, instead of re-reading files.

**get_file** -- Retrieve file contents from the index by hostname, repo, and path.

### Code mode

In code mode the server exposes one tool, **run**, instead of `search` and `get_file`. It takes a [Starlark](https://github.com/google/starlark-go) script (a Python dialect) that calls `search()` and `get_file()` as functions, with the same arguments and results as the tools. The script loops, filters and dedupes on the server, and only the value it assigns to `result` goes back to the model. This saves context when a question needs many searches or file reads, such as reading every file that matches a query and keeping a few lines of each:

```python
hits = search("sym:handleSearch", output_mode="files")
result = []
for hit in hits["results"]:
    repo, path = hit.split(":", 1)
    host, name = repo.split("/", 1)
    text = get_file(host, name, path)
    result.append({"file": hit, "lines": len(text.splitlines())})
```

A string `result` is returned as is, and anything else as JSON, followed by any `print()` output. Scripts have no file, network or environment access; they only reach the index through the two functions. Each run is limited to 100 `search`/`get_file` calls, 30 seconds, 10 million Starlark steps and 100,000 bytes of output (longer output is truncated and flagged). Errors return the message with the script line, so the model can fix the script and retry.

Code mode is off by default. Turn it on with `code_mode: true` globally or per index in the config, or per connection with `/mcp?codemode=true` (and off with `?codemode=false`):

```sh
claude mcp add --transport http zoekt 'http://localhost:8000/mcp?codemode=true'
```

## CLI Tools

```sh
export ZOEKT_URL=http://localhost:8000

# Search (ripgrep-style output)
zoekt-search 'lang:go func main'
zoekt-search -C 3 -l 'TODO'

# Get file
zoekt-get-file github.com/myorg/myrepo src/main.go
```

## REST API

```sh
# Trigger reindex
curl -X POST http://localhost:8000/api/reindex \
  -H 'Content-Type: application/json' \
  -d '{"repo": "github.com/myorg/myrepo"}'

# Check status
curl http://localhost:8000/api/reindex/{task-id}
```

## Building

Requires [just](https://github.com/casey/just).

```sh
just build            # build all binaries to build/
just test             # run tests
just docker-build     # build the Docker image
```
