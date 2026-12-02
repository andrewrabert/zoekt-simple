package server

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	git "github.com/go-git/go-git/v5"
	"github.com/go-git/go-git/v5/plumbing/object"
	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/sourcegraph/zoekt"
	"github.com/sourcegraph/zoekt/index"
	"github.com/sourcegraph/zoekt/search"
)

const testRepo = "github.com/org/repo"

var testFiles = map[string]string{
	"a.go":     "package a\n\nfunc needle() {}\n",
	"b.go":     "package b\n\n// needle here\nfunc other() {}\n",
	"README":   "nothing to see\n",
	"long.txt": strings.Repeat("needle filler line\n", 50),
}

// codeApp is an app over an index and a git repository with the same files.
func codeApp(t *testing.T) *app {
	t.Helper()
	dir := t.TempDir()
	builder, err := index.NewBuilder(index.Options{
		IndexDir:              filepath.Join(dir, "index"),
		RepositoryDescription: zoekt.Repository{Name: testRepo},
		DisableCTags:          true,
	})
	if err != nil {
		t.Fatal(err)
	}
	for name, content := range testFiles {
		if err := builder.AddFile(name, []byte(content)); err != nil {
			t.Fatal(err)
		}
	}
	if err := builder.Finish(); err != nil {
		t.Fatal(err)
	}
	searcher, err := search.NewDirectorySearcher(filepath.Join(dir, "index"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(searcher.Close)

	reposDir := filepath.Join(dir, "repos")
	commitFiles(t, filepath.Join(reposDir, "github.com", "org", "repo.git"), testFiles)
	return &app{searcher: searcher, reposDir: reposDir}
}

func commitFiles(t *testing.T, path string, files map[string]string) {
	t.Helper()
	repo, err := git.PlainInit(path, false)
	if err != nil {
		t.Fatal(err)
	}
	wt, err := repo.Worktree()
	if err != nil {
		t.Fatal(err)
	}
	for name, content := range files {
		if err := os.WriteFile(filepath.Join(path, name), []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
		if _, err := wt.Add(name); err != nil {
			t.Fatal(err)
		}
	}
	sig := &object.Signature{Name: "t", Email: "t@example.com", When: time.Now()}
	if _, err := wt.Commit("files", &git.CommitOptions{Author: sig}); err != nil {
		t.Fatal(err)
	}
}

func run(t *testing.T, a *app, code string) (string, error) {
	t.Helper()
	result, _, err := a.handleRun(context.Background(), nil, runArgs{Code: code})
	if err != nil {
		return "", err
	}
	return resultText(result), nil
}

func mustRun(t *testing.T, a *app, code string) string {
	t.Helper()
	out, err := run(t, a, code)
	if err != nil {
		t.Fatalf("run failed: %v", err)
	}
	return out
}

func setLimit[T any](t *testing.T, v *T, value T) {
	t.Helper()
	old := *v
	*v = value
	t.Cleanup(func() { *v = old })
}

func TestRunReturnsFilteredSearchResults(t *testing.T) {
	out := mustRun(t, codeApp(t), `
hits = search("needle f:\\.go$", output_mode="files")
result = {"total": hits["total_matches"], "files": hits["results"]}
`)
	var got struct {
		Total int      `json:"total"`
		Files []string `json:"files"`
	}
	if err := json.Unmarshal([]byte(out), &got); err != nil {
		t.Fatalf("result is not JSON: %v: %s", err, out)
	}
	want := []string{testRepo + ":a.go", testRepo + ":b.go"}
	if got.Total != 2 || !slices.Equal(got.Files, want) {
		t.Fatalf("got %+v, want 2 files %v", got, want)
	}
}

func TestRunSearchesThenReadsEachFile(t *testing.T) {
	out := mustRun(t, codeApp(t), `
hits = search("needle f:\\.go$", output_mode="files")
result = {}
for hit in hits["results"]:
    repo, path = hit.split(":", 1)
    host, name = repo.split("/", 1)
    text = get_file(host, name, path)
    result[path] = [l for l in text.splitlines() if l.startswith("func ")]
`)
	want := `{"a.go":["func needle() {}"],"b.go":["func other() {}"]}`
	if out != want {
		t.Fatalf("got %s, want %s", out, want)
	}
}

func TestRunLinesModeAndGetFileWindow(t *testing.T) {
	out := mustRun(t, codeApp(t), `
lines = search("needle f:a.go", context_lines=1)["results"]
window = get_file("github.com", "org/repo", "a.go", offset=2, limit=1)
result = [lines, window]
`)
	want := `[{"github.com/org/repo:a.go":{"2-3":"\nfunc needle() {}"}},"func needle() {}\n"]`
	if out != want {
		t.Fatalf("got %s, want %s", out, want)
	}
}

func TestRunStringResultIsReturnedAsIs(t *testing.T) {
	if out := mustRun(t, codeApp(t), `result = "plain text"`); out != "plain text" {
		t.Fatalf("got %q", out)
	}
}

func TestRunPrintOutputFollowsTheResult(t *testing.T) {
	out := mustRun(t, codeApp(t), "print('step 1')\nresult = 1\n")
	if out != "1\n\nprint output:\nstep 1\n" {
		t.Fatalf("got %q", out)
	}
}

func TestRunWithoutResultIsAnError(t *testing.T) {
	_, err := run(t, codeApp(t), `x = 1`)
	if err == nil || !strings.Contains(err.Error(), "assign its answer to result") {
		t.Fatalf("got %v", err)
	}
}

func TestRunErrorNamesTheLine(t *testing.T) {
	_, err := run(t, codeApp(t), "x = 1\ny = {}\nresult = y['missing']\n")
	if err == nil || !strings.Contains(err.Error(), "script:3:") || !strings.Contains(err.Error(), "missing") {
		t.Fatalf("got %v", err)
	}
}

func TestRunSyntaxErrorNamesTheLine(t *testing.T) {
	_, err := run(t, codeApp(t), "x = 1\nresult = (\n")
	if err == nil || !strings.Contains(err.Error(), "script:") {
		t.Fatalf("got %v", err)
	}
}

func TestRunBadQueryIsAnError(t *testing.T) {
	_, err := run(t, codeApp(t), `result = search("(unbalanced")`)
	if err == nil || !strings.Contains(err.Error(), "invalid query") {
		t.Fatalf("got %v", err)
	}
}

func TestRunMissingFileIsAnError(t *testing.T) {
	_, err := run(t, codeApp(t), `result = get_file("github.com", "org/repo", "nope.go")`)
	if err == nil || !strings.Contains(err.Error(), "file not found") {
		t.Fatalf("got %v", err)
	}
}

func TestRunWrongArgumentIsAnError(t *testing.T) {
	_, err := run(t, codeApp(t), `result = search(query="x", bogus=1)`)
	if err == nil || !strings.Contains(err.Error(), "bogus") {
		t.Fatalf("got %v", err)
	}
}

func TestRunHasNoHostAccess(t *testing.T) {
	for _, code := range []string{
		`load("os", "getenv")`,
		`result = open("/etc/passwd")`,
		`result = getenv("HOME")`,
		`import os`,
	} {
		if _, err := run(t, codeApp(t), code); err == nil {
			t.Errorf("%q succeeded, want an error", code)
		}
	}
}

func TestRunCallLimit(t *testing.T) {
	setLimit(t, &runMaxCalls, 3)
	_, err := run(t, codeApp(t), "for i in range(4):\n    search('needle')\nresult = 1\n")
	if err == nil || !strings.Contains(err.Error(), "more than 3") {
		t.Fatalf("got %v", err)
	}
}

func TestRunCallLimitIsPerRun(t *testing.T) {
	setLimit(t, &runMaxCalls, 2)
	a := codeApp(t)
	for range 3 {
		mustRun(t, a, "search('needle')\nsearch('needle')\nresult = 1\n")
	}
}

func TestRunStepLimit(t *testing.T) {
	setLimit(t, &runMaxSteps, 10_000)
	_, err := run(t, codeApp(t), "while True:\n    pass\n")
	if err == nil || !strings.Contains(err.Error(), "too many steps") {
		t.Fatalf("got %v", err)
	}
}

func TestRunTimeout(t *testing.T) {
	setLimit(t, &runTimeout, 50*time.Millisecond)
	setLimit(t, &runMaxSteps, 0)
	start := time.Now()
	_, err := run(t, codeApp(t), "while True:\n    pass\n")
	if err == nil || !strings.Contains(err.Error(), "ran longer than") {
		t.Fatalf("got %v", err)
	}
	if elapsed := time.Since(start); elapsed > 5*time.Second {
		t.Fatalf("took %s", elapsed)
	}
}

func TestRunOutputIsTruncatedAndFlagged(t *testing.T) {
	setLimit(t, &runOutputLimit, 100)
	out := mustRun(t, codeApp(t), `result = get_file("github.com", "org/repo", "long.txt")`)
	if !strings.HasPrefix(out, "needle filler line") || !strings.Contains(out, "[truncated: 100 of ") {
		t.Fatalf("got %q", out)
	}
}

func TestTruncateKeepsValidUTF8(t *testing.T) {
	out := truncate("aé", 2)
	if !strings.HasPrefix(out, "a\n") {
		t.Fatalf("got %q", out)
	}
}

func TestRunDescriptionNamesTheLimits(t *testing.T) {
	d := runToolDescription()
	for _, want := range []string{"100 search/get_file calls", "30s", `"%s" % x`} {
		if !strings.Contains(d, want) {
			t.Errorf("description lacks %q", want)
		}
	}
	if strings.Contains(d, "%!") {
		t.Errorf("description has a formatting error: %s", d)
	}
}

func httpSession(t *testing.T, codeMode bool, query string) *mcp.ClientSession {
	t.Helper()
	srv := New(Config{Searcher: codeApp(t).searcher, CodeMode: codeMode})
	mux := http.NewServeMux()
	srv.RegisterHandlers(mux)
	ts := httptest.NewServer(mux)
	t.Cleanup(ts.Close)

	client := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1.0.0"}, nil)
	session, err := client.Connect(context.Background(), &mcp.StreamableClientTransport{Endpoint: ts.URL + "/mcp" + query}, nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { session.Close() })
	return session
}

func toolNames(t *testing.T, session *mcp.ClientSession) []string {
	t.Helper()
	res, err := session.ListTools(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, tool := range res.Tools {
		names = append(names, tool.Name)
	}
	slices.Sort(names)
	return names
}

func TestHTTPToolsChoice(t *testing.T) {
	cases := []struct {
		codeMode bool
		query    string
		want     []string
	}{
		{false, "", []string{"get_file", "search"}},
		{false, "?codemode=true", []string{"run"}},
		{false, "?codemode=1", []string{"run"}},
		{true, "", []string{"run"}},
		{true, "?codemode=false", []string{"get_file", "search"}},
		{true, "?codemode=maybe", []string{"run"}},
	}
	for _, c := range cases {
		got := toolNames(t, httpSession(t, c.codeMode, c.query))
		if !slices.Equal(got, c.want) {
			t.Errorf("code_mode=%v %q: got %v, want %v", c.codeMode, c.query, got, c.want)
		}
	}
}

func TestHTTPRunTool(t *testing.T) {
	session := httpSession(t, false, "?codemode=true")
	res, err := session.ListTools(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	tool := res.Tools[0]
	if tool.Annotations == nil || !tool.Annotations.ReadOnlyHint {
		t.Errorf("run is not marked read-only: %+v", tool.Annotations)
	}

	call := func(code string) *mcp.CallToolResult {
		r, err := session.CallTool(context.Background(), &mcp.CallToolParams{
			Name:      runToolName,
			Arguments: map[string]any{"code": code},
		})
		if err != nil {
			t.Fatal(err)
		}
		return r
	}
	ok := call(`result = search("needle", output_mode="files")["returned"]`)
	if ok.IsError || resultText(ok) != "3" {
		t.Fatalf("got error=%v %q", ok.IsError, resultText(ok))
	}
	bad := call("result = undefined_name")
	if !bad.IsError || !strings.Contains(resultText(bad), "undefined") {
		t.Fatalf("got error=%v %q", bad.IsError, resultText(bad))
	}
}
