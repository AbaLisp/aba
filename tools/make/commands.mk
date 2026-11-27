# commands.mk: the command contract shared by every project.
# Copy unchanged to tools/make/commands.mk; fix it in the pillar snippet, and copy again.
#
# The Makefile sets its settings first, includes this file, then writes the
# recipes for build, lint, audit and test (see the template Makefile):
#
#   VERSION_FILE  file holding the version (VERSION, package.json, pyproject.toml, Cargo.toml)
#   VERSION_SYNC  optional command that rewrites derived version lines; run with --check by `version check`
#   RELEASE_FILES files release commits besides CHANGELOG.md (default: VERSION_FILE)
#   DEPS_STAMP    file target that installs dependencies; empty means there are none
#   BUILD_PATHS   what `clean` removes;  DEPS_PATHS  what `clean all` also removes
#   TEST_WORDS    the words `make test` accepts besides paths
#   RELEASE_TESTS the test words release runs (default: none, meaning `make test`'s default)
#   RELEASE_CHECK_CMD optional validation command when a repo can share checks
#   NO_RUN        why there is nothing to run, for libraries
#   dev_start, dev_stop, dev_status, dev_log, prod_setup, prod_start, ...
#                 one-line shell commands behind `make dev <word>` and `make prod <word>`
#   CLEAN_CMD     optional command `clean` runs first, such as stopping the app
#   VERSION_TOOL  path of the version tool, for a Makefile below the repo root
#   EXTRA_COMMANDS repo-only commands to list in help (their targets carry `## ` text);
#                 <name>_ARGS lists the words one of them accepts

SHELL := bash
.DEFAULT_GOAL := help
.DELETE_ON_ERROR:
MAKEFLAGS += --no-builtin-rules --no-print-directory

COMMANDS := help version bump release install build clean lint audit test dev prod
.PHONY: $(COMMANDS) $(EXTRA_COMMANDS)

# =============================================================================
# Arguments
# =============================================================================

# Words each command accepts. `test` also accepts paths that exist.
version_ARGS := check
bump_ARGS    := patch minor major
release_ARGS := dry-run
install_ARGS := deps env
clean_ARGS   := all
test_ARGS    := $(TEST_WORDS)
dev_ARGS     := start stop restart status log
prod_ARGS    := setup start stop restart status log

# Make reads `--dev` as one of its own flags, so arguments are bare words:
# `make dev start`. Make sees those words as extra goals, so they are split
# off here, checked, and given a rule that does nothing.
COMMAND := $(filter $(COMMANDS) $(EXTRA_COMMANDS),$(MAKECMDGOALS))
ARGS    := $(filter-out $(COMMANDS) $(EXTRA_COMMANDS),$(MAKECMDGOALS))

ifneq ($(and $(COMMAND),$(ARGS)),)
  ALLOWED_ARGS := $($(COMMAND)_ARGS) $(if $(filter test,$(COMMAND)),$(wildcard $(ARGS)))
  ifneq ($(words $(COMMAND)),1)
    $(error Arguments go to one command at a time: make <command> [args])
  else ifneq ($(filter-out $(ALLOWED_ARGS),$(ARGS)),)
    $(error make $(COMMAND) does not take '$(filter-out $(ALLOWED_ARGS),$(ARGS))'. See: make help)
  else ifneq ($(if $(filter-out test,$(COMMAND)),$(word 2,$(ARGS))),)
    $(error make $(COMMAND) takes one argument. See: make help)
  endif
  # phony, so a path argument is never reported as "up to date"
  .PHONY: $(ARGS)
  $(ARGS): ; @:
endif

ARG    := $(firstword $(ARGS))
TESTS   = $(ARGS)
DRY_RUN = $(filter dry-run,$(ARGS))

# =============================================================================
# install, and the commands that need it
# =============================================================================

# Dependencies come from DEPS_STAMP, a file target the Makefile writes, so they
# only reinstall when a manifest changes. build, lint, audit and test need them.
build lint audit test: $(DEPS_STAMP)

# The real env file is made once from the committed example and never rebuilt,
# since that would rotate every secret. Make never reads or includes it.
ENV_EXAMPLE := $(firstword $(wildcard .env.example))
ENV_FILE    := $(if $(ENV_EXAMPLE),.env)
GENENV      ?= tools/scripts/genenv

ifneq ($(ENV_EXAMPLE),)
$(ENV_FILE): $(ENV_EXAMPLE)
	$(if $(wildcard $@),@echo "[Warn]: $< changed after $@ was made. Add any new variables to $@ by hand" >&2,@$(GENENV) $<)
endif

install: $(if $(filter env,$(ARG)),,$(DEPS_STAMP)) $(if $(filter deps,$(ARG)),,$(ENV_FILE)) ## [deps|env] Install dependencies, and make .env the first time
	$(if $(DEPS_STAMP)$(ENV_FILE),@:,@echo "Nothing to install: no dependencies and no .env.example")

build: ## Build the artifacts into build/
lint:  ## Check style, static analysis and generated code
audit: ## Check dependencies for known vulnerabilities
test:  ## [<word>|<path>...] Run tests (default: all; words listed below)

# =============================================================================
# dev and prod
# =============================================================================

# `make dev start` runs the Makefile's dev_start command. restart defaults to
# stop then start. A library sets NO_RUN to say why there is nothing to run.
dev:  ## <start|stop|restart|status|log> Run the development build
prod: ## <setup|start|stop|restart|status|log> Run the production build (setup once, as root via sudo)
dev:  $(if $(NO_RUN),,$(if $(filter start restart,$(ARG)),install))
prod: $(if $(NO_RUN),,$(if $(filter setup start restart,$(ARG)),$(ENV_FILE)))

dev prod:
	$(if $(ARG),,$(error make $@ needs one of: $($@_ARGS)))
	$(if $(NO_RUN),@echo "Nothing to run: $(NO_RUN)",@$(or $($@_$(ARG)),$(if $(filter restart,$(ARG)),$(if $($@_stop),$($@_stop) && $($@_start))),echo "make $@ $(ARG): nothing to do in this project"))

# =============================================================================
# Versions and releases
# =============================================================================

VERSION_TOOL  ?= tools/scripts/version
RELEASE_FILES ?= $(VERSION_FILE)
RELEASE_CHECK_CMD ?= $(MAKE) version check && $(MAKE) lint && $(MAKE) audit && $(MAKE) test $(RELEASE_TESTS) && $(MAKE) build

# Release tags are signed. A project can set SIGNED_TAGS := no; one run can
# pass SIGNED_TAGS=no on the command line.
SIGNED_TAGS ?= yes
export SIGNED_TAGS

version: ## [check] Print the version; check that every manifest agrees
	@$(VERSION_TOOL) get $(VERSION_FILE)$(if $(filter check,$(ARG)),$(if $(VERSION_SYNC), >/dev/null && $(VERSION_SYNC) --check >/dev/null && echo "Versions agree"))

bump: ## <patch|minor|major> Raise the version, ready for review
	$(if $(ARG),,$(error make bump needs one of: $(bump_ARGS)))
	@$(VERSION_TOOL) bump $(ARG) $(VERSION_FILE)
	$(if $(VERSION_SYNC),@$(VERSION_SYNC) >/dev/null)

release: ## [dry-run] Check, lint, audit, test and build, then commit and sign a tag (you push)
	@$(VERSION_TOOL) check-release $(RELEASE_FILES)
	$(if $(DRY_RUN),,@$(RELEASE_CHECK_CMD))
	$(if $(DRY_RUN),,@$(VERSION_TOOL) release $(RELEASE_FILES))

# =============================================================================
# clean
# =============================================================================

# Only paths that exist, so rm never sees a missing operand
CLEAN_PATHS  = $(wildcard $(BUILD_PATHS) $(if $(filter all,$(ARG)),$(DEPS_PATHS)))
# Anything that resolves to the project root or outside it
UNSAFE_PATHS = $(filter-out $(CURDIR)/%,$(abspath $(CLEAN_PATHS)))

# The one place rm -rf is allowed: only the declared BUILD_PATHS and
# DEPS_PATHS that exist, never the project root or outside it, never .env.
clean: ## [all] Remove build output; all also removes installed dependencies
	$(if $(UNSAFE_PATHS),$(error Refusing to remove paths outside the project: $(UNSAFE_PATHS)))
	$(if $(CLEAN_CMD),@$(CLEAN_CMD))
	@echo "$(if $(CLEAN_PATHS),Removing: $(CLEAN_PATHS),Nothing to clean)"
	$(if $(CLEAN_PATHS),@rm -rf -- $(CLEAN_PATHS))

# =============================================================================
# help
# =============================================================================

# awk: split each `name: ## text` line at the `## `, remember the text by
# target name, then print in COMMANDS order so help reads the same everywhere
help: ## Show this help
	@echo "Usage: make <command> [args]   <x> required, [x] optional"
	@echo ""
	@awk -v order="$(COMMANDS) $(EXTRA_COMMANDS)" 'BEGIN { FS = ":[^#]*## " } \
		/^[a-z][a-z-]*:[^#]*## / { if (!($$1 in text)) text[$$1] = $$2 } \
		END { n = split(order, names, " "); \
			for (i = 1; i <= n; i++) if (names[i] in text) printf "  %-15s %s\n", names[i], text[names[i]] }' \
		$(MAKEFILE_LIST)
	$(if $(TEST_WORDS),@echo "" && echo "Test words: $(TEST_WORDS)")
	$(if $(NO_RUN),@echo "" && echo "dev and prod: nothing to run ($(NO_RUN))")
