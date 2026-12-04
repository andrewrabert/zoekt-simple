set default-list := true
set dotenv-load := true
set dotenv-override := true

default-env := '''
    ZOEKT_CONFIG=config.yaml
    ZOEKT_LISTEN=:8000
    ZOEKT_URL=http://localhost:8000
'''

default-config := '''
    data_dir: ./data
    indexes:
      default: {}
    mirrors:
      - git:
          urls:
            - https://github.com/andrewrabert/zoekt-simple
            - https://github.com/sourcegraph/zoekt
'''

# Ensure git submodules are initialized
[private]
ensure-submodules:
    @if [ ! -f zoekt/go.mod ]; then git submodule update --init; fi

# Write .env with defaults if missing
[private]
ensure-env:
    @[ -f .env ] || { cat <<< '{{default-env}}' > .env; echo "wrote .env"; }

# Write config.yaml with defaults if missing
[private]
ensure-config:
    #!/usr/bin/env bash
    set -euo pipefail
    config="${ZOEKT_CONFIG:-config.yaml}"
    [ -f "$config" ] || { cat <<< '{{default-config}}' > "$config"; echo "wrote $config"; }

# Build the Go binaries (the parity reference)
[group: 'go']
go-build: ensure-submodules
    CGO_ENABLED=0 go build -o build/ ./cmd/...
    cd zoekt && CGO_ENABLED=0 go build -o ../build/ ./cmd/...

# Run the Go tests
[group: 'go']
[positional-arguments]
go-test *args:
    go test "$@" ./...

[group: 'test']
test:
    cargo test --tests --workspace --all-targets

[group: 'check']
check:
    cargo check --tests --workspace --all-targets

[group: 'check']
ci: test
    cargo clippy --workspace --all-targets --all-features -- --deny warnings
    cargo fmt --all -- --check
    cargo update --locked --package zoekt-simple

[group: 'check']
clippy:
    cargo clippy --workspace --all-targets --all-features -- --deny warnings

[group: 'check']
outdated:
    cargo outdated --workspace --root-deps-only --exit-code 1

[group: 'misc']
build:
    cargo build

[group: 'misc']
fmt:
    cargo fmt --all

# install zoekt-simple from this checkout
[group: 'misc']
install:
    cargo install --force --path crates/zoekt-simple

# Compare the Go and Rust servers
[group: 'check']
[positional-arguments]
parity *args: go-build
    cargo build --release --package zoekt-simple --package parity
    ./target/release/parity --left "build/zoekt-server" --right "target/release/zoekt-simple server" "$@"

# Compare the Go and Rust mirror commands against a mock code host
[group: 'check']
[positional-arguments]
mirror-parity *args: go-build
    cargo build --release --package zoekt-simple --package parity
    ./target/release/mirror-parity "$@"

# Benchmark the Go and Rust servers; pass --real NAME=PATH for each repository
[group: 'check']
[positional-arguments]
bench *args: go-build
    cargo build --release --package zoekt-simple --package parity
    ./target/release/bench "$@"

# Build the Docker image
[group: "docker"]
docker-build tag="zoekt-simple:latest":
    docker build -t {{tag}} .

# Build and run the Docker image
[group: "docker"]
docker-run tag="zoekt-simple:latest" *args="":
    just docker-build {{tag}}
    docker run --rm {{args}} {{tag}}

# Run the server
[group: "run"]
[positional-arguments]
server *args: ensure-env ensure-config
    cargo run --release -- server "$@"

# Search the running server
[group: "run"]
[positional-arguments]
search *args: ensure-env
    cargo run --release -- search "$@"

# Get a file from the running server
[group: "run"]
[positional-arguments]
get-file *args: ensure-env
    cargo run --release -- get-file "$@"
