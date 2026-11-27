# Bump command for `version`. Sourced only.

# GetNextVersion <version> <part>
# Prints the version with <part> raised and every smaller part reset to 0:
# 0.3.1 gives 1.0.0, 0.4.0 or 0.3.2
# Intended for output capture
# Can Return [SUCCESS, INVALID_ARGS]
GetNextVersion() {
    local version="$1"
    local part="$2"

    local major minor patch
    IFS=. read -r major minor patch <<< "${version}"

    # 10#: read "08" as eight, not as a broken octal number
    case "${part}" in
        major) echo "$((10#${major} + 1)).0.0" ;;
        minor) echo "$((10#${major})).$((10#${minor} + 1)).0" ;;
        patch) echo "$((10#${major})).$((10#${minor})).$((10#${patch} + 1))" ;;
        *)
            printError "the part to raise must be patch, minor or major, not '${part}'. Nothing was changed."
            return $INVALID_ARGS
            ;;
    esac
    return $SUCCESS
}

# BumpVersion <part> <file>
# Raises the version in the file. Only edits the file, so the change can be
# reviewed before `make release` commits it. Refuses a second bump on top of
# an uncommitted one, which would skip a version
# Can Return [SUCCESS, FAIL, INVALID_ARGS, INVALID_FILE, NO_VERSION, ALREADY_BUMPED]
BumpVersion() {
    local part="$1"
    local file="$2"

    if git rev-parse --is-inside-work-tree >/dev/null 2>&1 && ! git diff --quiet HEAD -- "${file}" 2>/dev/null; then
        printError "${file} already has uncommitted changes, so a bump would skip a version. Nothing was changed."
        printHint "See them:   git diff ${file}"
        printHint "Undo them:  git checkout -- ${file}"
        return $ALREADY_BUMPED
    fi

    local oldVersion
    oldVersion="$(ReadVersion "${file}")" || return $?

    local newVersion
    newVersion="$(GetNextVersion "${oldVersion}" "${part}")" || return $?

    WriteVersion "${file}" "${oldVersion}" "${newVersion}" || return $?

    printSuccess "${file}: ${oldVersion} -> ${newVersion}. Review it, then: make release"
    return $SUCCESS
}
