# CHANGELOG.md handling for `version release`. Sourced only.
# Format: https://keepachangelog.com/en/1.1.0/

CHANGELOG_FILE="CHANGELOG.md"
UNRELEASED_HEADING="## [Unreleased]"

# GetUnreleasedNotes
# Prints what is under "## [Unreleased]" in CHANGELOG.md, up to the next
# release heading, without the blank lines around it
# Intended for output capture
# Can Return [SUCCESS, INVALID_FILE]
GetUnreleasedNotes() {
    [ -f "${CHANGELOG_FILE}" ] || return $INVALID_FILE

    local line
    local inside=0
    local notes=""
    while IFS= read -r line; do
        case "${line}" in
            "${UNRELEASED_HEADING}"*) inside=1; continue ;;
            "## "*) [ "${inside}" -eq 1 ] && break ;;
        esac
        [ "${inside}" -eq 1 ] && notes+="${line}"$'\n'
    done < "${CHANGELOG_FILE}"

    # drop the blank lines before and after: ${notes%%[![:space:]]*} is the
    # leading whitespace, ${notes##*[![:space:]]} the trailing
    notes="${notes#"${notes%%[![:space:]]*}"}"
    notes="${notes%"${notes##*[![:space:]]}"}"
    [ -n "${notes}" ] && printf '%s\n' "${notes}"
    return $SUCCESS
}

# DateChangelog <version> <date>
# Adds "## [<version>] - <date>" right under "## [Unreleased]", so the notes
# there become this release's and Unreleased starts empty. Writes through the
# original file to keep its permissions
# Can Return [SUCCESS, FAIL]
DateChangelog() {
    local version="$1"
    local date="$2"

    local tmpFile
    tmpFile="$(mktemp)" || return $FAIL
    trap 'rm -f -- "${tmpFile}"' RETURN

    local line
    local found=0
    while IFS= read -r line || [ -n "${line}" ]; do
        printf '%s\n' "${line}"
        if [ "${found}" -eq 0 ] && [ "${line}" = "${UNRELEASED_HEADING}" ]; then
            printf '\n## [%s] - %s\n' "${version}" "${date}"
            found=1
        fi
    done < "${CHANGELOG_FILE}" > "${tmpFile}" || return $FAIL
    [ "${found}" -eq 1 ] || return $FAIL

    cat -- "${tmpFile}" > "${CHANGELOG_FILE}" || return $FAIL
    return $SUCCESS
}
