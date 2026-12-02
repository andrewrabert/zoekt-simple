package server

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"strings"
	"sync"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"go.starlark.net/lib/json"
	"go.starlark.net/starlark"
	"go.starlark.net/syntax"
)

const runToolName = "run"

// Limits of one run. Variables so tests can lower them.
var (
	runTimeout     = 30 * time.Second
	runMaxSteps    = uint64(10_000_000)
	runMaxCalls    = 100
	runOutputLimit = 100_000
)

var runFileOptions = &syntax.FileOptions{
	Set:             true,
	While:           true,
	TopLevelControl: true,
	GlobalReassign:  true,
}

const codeModeInstructions = `Code search across indexed repositories. Write a Starlark (Python dialect) script for the run tool: it calls search and get_file as functions, loops, filters and dedupes on the server, and assigns only the answer to result.`

const runDescription = `Run a Starlark script (a Python dialect) that searches code and reads files, and return only its answer.

Functions:
- search(query, max_results=50, output_mode="lines", context_lines=0) returns a dict {total_matches, returned, truncated, results}. output_mode is one of:
  - "lines": results maps "repo:path" to {"line" or "start-end": text}
  - "files": results is a sorted list of "repo:path"
  - "repos": results is a sorted list of repository names
  - "repos_detail": results is a list of {name, branches: [{name, version}], latest_commit_date, index_time}
- get_file(hostname, repo, path, offset=0, limit=0) returns the file content as a string. A "repo:path" from search splits into hostname, repo and path at the first "/" of the repo and the ":", e.g. "github.com/org/repo:src/a.go" is hostname "github.com", repo "org/repo", path "src/a.go".
- json.encode(value) and json.decode(string).
- print(...) output is returned after the result.

Assign the answer to result: a string is returned as is, anything else as JSON. Return only what is needed: filter, dedupe and count in the script. When truncated is true there are more matches: refine the query, raise max_results, or iterate by repo (r:) or path (f:).

Query syntax:
- Multiple terms are AND'd: "class needle"; use "or" for alternatives
- Quotes for phrases: "\"class Needle\""; - to negate: "needle -hay", "-file:java"
- r: or repo: filters by repo, f: or file: by path (regex, e.g. f:\.py$), lang: by language, sym: matches symbol definitions, case:yes is case-sensitive

Starlark differs from Python: no imports, classes, exceptions (try/except) or f-strings; use "%%s" %% x or str.format.

Limits per run: %d search/get_file calls, %s, %d steps, and %d bytes of output (longer output is truncated and flagged).

Example:
hits = search("sym:handleSearch", output_mode="files")
result = []
for hit in hits["results"]:
    repo, path = hit.split(":", 1)
    host, name = repo.split("/", 1)
    text = get_file(host, name, path)
    result.append({"file": hit, "lines": len(text.splitlines())})`

func runToolDescription() string {
	return fmt.Sprintf(runDescription, runMaxCalls, runTimeout, runMaxSteps, runOutputLimit)
}

type runArgs struct {
	Code string `json:"code" jsonschema:"Starlark script that assigns its answer to result"`
}

func (a *app) handleRun(ctx context.Context, _ *mcp.CallToolRequest, args runArgs) (_ *mcp.CallToolResult, _ any, err error) {
	ctx, cancel := context.WithTimeout(ctx, runTimeout)
	defer cancel()

	start := time.Now()
	calls := &callBudget{max: runMaxCalls}
	defer func() {
		slog.Info("run complete", "calls", calls.used(), "duration", time.Since(start), "error", err)
	}()

	var printed strings.Builder
	thread := &starlark.Thread{
		Name: runToolName,
		Print: func(_ *starlark.Thread, msg string) {
			printed.WriteString(msg)
			printed.WriteByte('\n')
		},
	}
	thread.SetMaxExecutionSteps(runMaxSteps)

	stop := context.AfterFunc(ctx, func() {
		thread.Cancel(fmt.Sprintf("the script ran longer than %s", runTimeout))
	})
	defer stop()

	globals, err := starlark.ExecFileOptions(runFileOptions, thread, "script", args.Code, a.scriptFunctions(ctx, calls))
	if err != nil {
		return nil, nil, scriptError(err)
	}

	value, ok := globals["result"]
	if !ok {
		return nil, nil, errors.New("the script must assign its answer to result")
	}
	text, err := encodeResult(thread, value)
	if err != nil {
		return nil, nil, err
	}
	if printed.Len() > 0 {
		text += "\n\nprint output:\n" + printed.String()
	}
	return &mcp.CallToolResult{
		Content: []mcp.Content{&mcp.TextContent{Text: truncate(text, runOutputLimit)}},
	}, nil, nil
}

func (a *app) scriptFunctions(ctx context.Context, calls *callBudget) starlark.StringDict {
	search := starlark.NewBuiltin("search", func(thread *starlark.Thread, b *starlark.Builtin, args starlark.Tuple, kwargs []starlark.Tuple) (starlark.Value, error) {
		var sa searchArgs
		if err := starlark.UnpackArgs(b.Name(), args, kwargs,
			"query", &sa.Query,
			"max_results?", &sa.MaxResults,
			"output_mode?", &sa.OutputMode,
			"context_lines?", &sa.ContextLines,
		); err != nil {
			return nil, err
		}
		if err := calls.take(); err != nil {
			return nil, err
		}
		result, _, err := a.handleSearch(ctx, nil, sa)
		if err != nil {
			return nil, err
		}
		return starlark.Call(thread, json.Module.Members["decode"], starlark.Tuple{starlark.String(resultText(result))}, nil)
	})

	getFile := starlark.NewBuiltin("get_file", func(_ *starlark.Thread, b *starlark.Builtin, args starlark.Tuple, kwargs []starlark.Tuple) (starlark.Value, error) {
		var ga getFileArgs
		if err := starlark.UnpackArgs(b.Name(), args, kwargs,
			"hostname", &ga.Hostname,
			"repo", &ga.Repo,
			"path", &ga.Path,
			"offset?", &ga.Offset,
			"limit?", &ga.Limit,
		); err != nil {
			return nil, err
		}
		if err := calls.take(); err != nil {
			return nil, err
		}
		result, _, err := a.handleGetFile(ctx, nil, ga)
		if err != nil {
			return nil, err
		}
		return starlark.String(resultText(result)), nil
	})

	return starlark.StringDict{
		"search":   search,
		"get_file": getFile,
		"json":     json.Module,
	}
}

type callBudget struct {
	mu    sync.Mutex
	max   int
	count int
}

func (c *callBudget) take() error {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.count >= c.max {
		return fmt.Errorf("more than %d search/get_file calls in one run; narrow the query or split the work", c.max)
	}
	c.count++
	return nil
}

func (c *callBudget) used() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.count
}

func resultText(result *mcp.CallToolResult) string {
	var b strings.Builder
	for _, c := range result.Content {
		if t, ok := c.(*mcp.TextContent); ok {
			b.WriteString(t.Text)
		}
	}
	return b.String()
}

// scriptError gives the model what it needs to fix the script: the
// message and the line it happened on.
func scriptError(err error) error {
	var evalErr *starlark.EvalError
	if errors.As(err, &evalErr) {
		return errors.New(evalErr.Backtrace())
	}
	return err
}

func encodeResult(thread *starlark.Thread, value starlark.Value) (string, error) {
	if s, ok := value.(starlark.String); ok {
		return string(s), nil
	}
	encoded, err := starlark.Call(thread, json.Module.Members["encode"], starlark.Tuple{value}, nil)
	if err != nil {
		return "", fmt.Errorf("result cannot be encoded as JSON: %v", err)
	}
	return string(encoded.(starlark.String)), nil
}

func truncate(text string, limit int) string {
	if len(text) <= limit {
		return text
	}
	return strings.ToValidUTF8(text[:limit], "") + fmt.Sprintf("\n\n[truncated: %d of %d bytes returned; return less, e.g. filter or count in the script]", limit, len(text))
}
