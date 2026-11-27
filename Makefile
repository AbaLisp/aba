# Makefile: project commands for Aba, a small typed Lisp. Run
# `make help`. Requires: a Rust toolchain (rustup), make, bash.

# rustup installs into ~/.cargo/bin, which a non-login shell may not have
export PATH := $(HOME)/.cargo/bin:$(PATH)

VERSION_FILE := Cargo.toml
BUILD_PATHS  := build target
DEPS_PATHS   :=
DEPS_STAMP   := target/.deps-fetched
TEST_WORDS   := unit integration
EXTRA_COMMANDS := deploy fmt
deploy_ARGS := local system
PREFIX ?= $(if $(filter system,$(ARG)),/usr/local,$(HOME)/.local)

# The library the tests use: a frozen copy of the modules they call, so
# they never depend on a library being written beside them.
TEST_LIBRARY := $(CURDIR)/crates/lanta/tests/fixtures/lib

dev_start = cargo run --quiet

include tools/make/commands.mk
include tools/make/common.mk

# A test argument is a word (`unit`) or a file
# (`crates/lanta/tests/unit/session.rs`), which runs only that file's module
# inside its kind's test binary. The kind is the folder the file is in.
test_args = $(if $(filter $(TEST_WORDS),$1),--test $1,--test $(notdir $(patsubst %/,%,$(dir $1))) $(basename $(notdir $1))::)

# Fetches every dependency when a manifest changes.
$(DEPS_STAMP): Cargo.toml Cargo.lock $(wildcard crates/*/Cargo.toml)
	@cargo fetch --quiet
	@mkdir -p $(@D)
	@touch $@

# build/bin/aba: the core alone. A library is installed on its own, into
# lib/aba beside bin, or put on ABA_PATH.
build:
	@cargo build --release --quiet
	@rm -rf build/bin build/lib
	@mkdir -p build/bin
	@cp target/release/aba build/bin/aba
	@$(log_success) "built build/bin/aba"

deploy: build ## [local|system] Build and install Aba (default: local)
	@as=$$([ "$(ARG)" = system ] && [ "$$EUID" -ne 0 ] && echo sudo); \
	$$as install -Dm755 build/bin/aba "$(PREFIX)/bin/aba"
	@$(log_success) "installed $(PREFIX)/bin/aba"

fmt: ## Format the code the way lint checks it
	@cargo fmt --all

lint:
	@cargo fmt --all --check
	@cargo clippy --quiet --workspace --all-targets -- -D warnings

audit:
	@if command -v cargo-audit >/dev/null; then cargo audit; \
	else $(log_warning) "cargo-audit is not installed: cargo install cargo-audit"; fi

test:
	@export ABA_PATH="$(TEST_LIBRARY)"; \
	$(if $(TESTS),$(foreach t,$(TESTS),cargo test --quiet $(call test_args,$(t)) &&) true,cargo test --quiet --workspace)
