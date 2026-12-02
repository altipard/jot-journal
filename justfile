# Jot's everyday tasks. `just` lists them.

[private]
default:
    @just --list

# Open the window, optionally at a day: just run 2026-12-01
run *args:
    cargo run -- open {{args}}

# Run a CLI command: just jot list --json
jot *args:
    cargo run --quiet -- {{args}}

# Run the tests
test *args:
    bin/test {{args}}

# Clippy, with warnings as errors
lint:
    cargo clippy --all-targets -- -D warnings

# Lint and test: what every commit should pass
check: lint test

# Release build into target/release/jot
build:
    bin/build

# Render the window offscreen into docs/shots: just shots de
shots lang="en":
    JOT_LANG={{lang}} bin/screenshots

# Install the app: Jot.app on macOS, a pacman package on Arch
install:
    {{ if os() == "macos" { "bin/install-macos" } else { "bin/install" } }}

# Install only the jot command into ~/.cargo/bin
install-cli:
    cargo install --path .
