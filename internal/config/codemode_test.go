package config

import (
	"testing"

	"gopkg.in/yaml.v3"
)

func TestResolvedCodeMode(t *testing.T) {
	var cfg YAMLConfig
	err := yaml.Unmarshal([]byte(`
code_mode: true
indexes:
  inherits: {}
  off:
    code_mode: false
`), &cfg)
	if err != nil {
		t.Fatal(err)
	}
	if !cfg.ResolvedCodeMode(cfg.Indexes["inherits"]) {
		t.Error("index without code_mode should inherit the global true")
	}
	if cfg.ResolvedCodeMode(cfg.Indexes["off"]) {
		t.Error("index code_mode: false should win over the global true")
	}

	var plain YAMLConfig
	if err := yaml.Unmarshal([]byte("indexes:\n  on:\n    code_mode: true\n  other: {}\n"), &plain); err != nil {
		t.Fatal(err)
	}
	if !plain.ResolvedCodeMode(plain.Indexes["on"]) || plain.ResolvedCodeMode(plain.Indexes["other"]) {
		t.Error("code_mode should default to false and be settable per index")
	}
}
