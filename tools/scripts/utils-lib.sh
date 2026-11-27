# Shared logic for all scripts in this project. Sourced only.

SUCCESS=0
FAIL=1

printSuccess() {
    echo -e "\033[0;32m[Success]:\033[0m $*"
}

printError() {
    echo -e "\033[0;31m[Error]:\033[0m $*" >&2
}

printWarn() {
    echo -e "\033[0;33m[Warn]:\033[0m $*" >&2
}

# PrintUsage <toolName> <?descriptor>
PrintUsage() {
    local toolName="$1"
    local descriptor="${2:-[commands] [options]}"
    echo "Usage: ${toolName} ${descriptor}"
}

# PrintCommand <name> <description>
PrintCommand() {
    local name="$1"
    local description="$2"
    printf "  %-20s %s\n" "${name}" "${description}"
}

# PrintOption <short> <long> <description> <?default>
PrintOption() {
    local short="$1"
    local long="$2"
    local description="$3"
    local default="${4:-}"

    local flags="-${short} | --${long}"
    if [ -n "${default}" ]; then
        printf "  %-24s %s (default: %s)\n" "${flags}" "${description}" "${default}"
    else
        printf "  %-24s %s\n" "${flags}" "${description}"
    fi
}

# printHint <text>
# An indented next step under an error, such as the command that fixes it
printHint() {
    echo "    $*" >&2
}
