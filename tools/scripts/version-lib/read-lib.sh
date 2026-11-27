# Finding and rewriting the version line for `version`. Sourced only.

# matches a "version": "1.2.3" line in package.json or plugin.json, capturing 1.2.3
JSON_VERSION_REGEX='^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"([0-9]+\.[0-9]+\.[0-9]+)"'
# matches a version = "1.2.3" line at the start of a line in TOML, capturing 1.2.3
TOML_VERSION_REGEX='^version[[:space:]]*=[[:space:]]*"([0-9]+\.[0-9]+\.[0-9]+)"'
# matches a line holding only 1.2.3, capturing it
PLAIN_VERSION_REGEX='^([0-9]+\.[0-9]+\.[0-9]+)$'

# GetVersionRegex <file>
# Prints the regex that finds the version line in this kind of file
# Intended for output capture
# Can Return [SUCCESS, INVALID_FILE]
GetVersionRegex() {
    local file="$1"

    case "$(basename -- "${file}")" in
        package.json|plugin.json)  echo "${JSON_VERSION_REGEX}" ;;
        pyproject.toml|Cargo.toml) echo "${TOML_VERSION_REGEX}" ;;
        VERSION)                   echo "${PLAIN_VERSION_REGEX}" ;;
        *)
            printError "unsupported version file: ${file}"
            return $INVALID_FILE
            ;;
    esac
    return $SUCCESS
}

# ReadVersion <file>
# Prints the first version found in the file. The first match is the
# project's own version; later ones belong to tool or dependency tables
# Intended for output capture
# Can Return [SUCCESS, INVALID_FILE, NO_VERSION]
ReadVersion() {
    local file="$1"
    if [ ! -f "${file}" ]; then
        printError "version file not found: ${file}"
        return $INVALID_FILE
    fi

    local regex
    regex="$(GetVersionRegex "${file}")" || return $INVALID_FILE

    local line
    # `|| [ -n ... ]` also reads a last line that has no trailing newline
    while IFS= read -r line || [ -n "${line}" ]; do
        if [[ "${line}" =~ ${regex} ]]; then
            echo "${BASH_REMATCH[1]}"
            return $SUCCESS
        fi
    done < "${file}"

    printError "no MAJOR.MINOR.PATCH version found in ${file}"
    return $NO_VERSION
}

# WriteVersion <file> <oldVersion> <newVersion>
# Replaces the version on the first version line only, leaving the rest of
# the file byte for byte. Writes through the original file to keep its
# permissions
# Can Return [SUCCESS, FAIL, INVALID_FILE]
WriteVersion() {
    local file="$1"
    local oldVersion="$2"
    local newVersion="$3"

    local regex
    regex="$(GetVersionRegex "${file}")" || return $INVALID_FILE

    local tmpFile
    tmpFile="$(mktemp)" || return $FAIL
    trap 'rm -f -- "${tmpFile}"' RETURN

    local line
    local replaced=0
    while IFS= read -r line || [ -n "${line}" ]; do
        if [ "${replaced}" -eq 0 ] && [[ "${line}" =~ ${regex} ]]; then
            line="${line/"${oldVersion}"/"${newVersion}"}"
            replaced=1
        fi
        printf '%s\n' "${line}"
    done < "${file}" > "${tmpFile}" || return $FAIL

    cat -- "${tmpFile}" > "${file}" || return $FAIL
    return $SUCCESS
}
