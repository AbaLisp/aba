# common.mk: helpers for recipes. Include after commands.mk.
#
# Logging, one line each:
#   @$(log_info) "building"            @$(log_warning) "lint: not implemented yet"
#   @$(log_success) "done"             @$(log_error) "no compiler found"
#
# Checks, each a shell command that stops the recipe with an error when it fails:
#   @$(call abort,<message>[,<code>])          print the error, exit with <code> (default 1)
#   @$(call assert,<test>,<message>)           stop unless `test <test>` holds
#   @$(call file?,<path>)                      stop unless the file exists
#   @$(call dir?,<path>)                       stop unless the directory exists
#   @$(call command?,<name>[,<how to install>])  stop unless the command is on PATH
#
# Arguments are split on commas, so a message must not contain one.

RED    := \033[0;31m
GREEN  := \033[0;32m
YELLOW := \033[0;33m
BLUE   := \033[0;34m
NC     := \033[0m

log_success = printf "$(GREEN)[SUCCESS]$(NC) %s\n"
log_error   = printf "$(RED)[ERROR]$(NC) %s\n" >&2
log_warning = printf "$(YELLOW)[WARNING]$(NC) %s\n"
log_info    = printf "$(BLUE)[INFO]$(NC) %s\n"

abort    = { $(log_error) "$(1)"; exit $(or $(2),1); }
assert   = test $(1) || $(call abort,$(2))
file?    = [ -f "$(1)" ] || $(call abort,missing file: $(1))
dir?     = [ -d "$(1)" ] || $(call abort,missing directory: $(1))
command? = command -v "$(1)" >/dev/null || $(call abort,$(1) is not installed$(if $(2),. Install it:   $(2)))
