# Upgrade command for `version`. Sourced only.
#
# `make upgrade` moves an install that was deployed with `git clone` to a
# release tag. The install lives on a local branch, UPGRADE_BRANCH, that is
# reset to each release in turn, so `main` is never touched there. Migrations
# in MIGRATIONS_DIR, named to-v<version>-<what>, run oldest first.
# Sources: man git-verify-tag ; man git-tag (--sort=-v:refname, --points-at)

UPGRADE_BRANCH="release"
MIGRATIONS_DIR="tools/migrations"
# the version this install's migrations have reached; .run/ is never committed
MIGRATED_FILE=".run/migrated-version"

# matches v1.2.3 exactly, capturing 1.2.3
RELEASE_TAG_REGEX='^v([0-9]+\.[0-9]+\.[0-9]+)$'
# matches 1.2.3 exactly
VERSION_REGEX='^[0-9]+\.[0-9]+\.[0-9]+$'
# matches a changelog release heading such as "## [1.2.3] - 2026-10-16", capturing 1.2.3
SECTION_REGEX='^## \[([0-9]+\.[0-9]+\.[0-9]+)\]'
# matches a migration name such as to-v1.2.3-move-env-files, capturing 1.2.3
MIGRATION_REGEX='^to-v([0-9]+\.[0-9]+\.[0-9]+)-'

# VersionIsOlder <version> <thanVersion>
# True if <version> comes before <thanVersion>: 0.9.0 is older than 0.10.0
# Can Return [SUCCESS, FAIL]
VersionIsOlder() {
    local -a a
    local -a b
    IFS=. read -r -a a <<< "$1"
    IFS=. read -r -a b <<< "$2"

    local i
    for i in 0 1 2; do
        # 10#: read "08" as eight, not as a broken octal number
        ((10#${a[i]} < 10#${b[i]})) && return $SUCCESS
        ((10#${a[i]} > 10#${b[i]})) && return $FAIL
    done
    return $FAIL
}

# IsNewRelease <version> <fromVersion> <toVersion>
# True if <version> is after <fromVersion> and no later than <toVersion>
# Can Return [SUCCESS, FAIL]
IsNewRelease() {
    VersionIsOlder "$2" "$1" || return $FAIL
    VersionIsOlder "$3" "$1" && return $FAIL
    return $SUCCESS
}

# GetNewestRelease
# Prints the newest version that has a v<version> tag
# Intended for output capture
# Can Return [SUCCESS, NO_RELEASE]
GetNewestRelease() {
    local tag
    while IFS= read -r tag; do
        if [[ "${tag}" =~ ${RELEASE_TAG_REGEX} ]]; then
            echo "${BASH_REMATCH[1]}"
            return $SUCCESS
        fi
    done < <(git tag --list 'v*' --sort=-v:refname)
    return $NO_RELEASE
}

# GetMigratedVersion <currentVersion>
# Prints the version this install's migrations have reached. An install that
# never upgraded has run none, and is as new as the code it was cloned with
# Intended for output capture
# Can Return [SUCCESS]
GetMigratedVersion() {
    local currentVersion="$1"

    local version=""
    [ -f "${MIGRATED_FILE}" ] && IFS= read -r version < "${MIGRATED_FILE}"
    [[ "${version}" =~ ${VERSION_REGEX} ]] || version="${currentVersion}"
    echo "${version}"
    return $SUCCESS
}

# SetMigratedVersion <version>
# Records that this install's migrations have reached <version>
# Can Return [SUCCESS, FAIL]
SetMigratedVersion() {
    mkdir -p -- "$(dirname -- "${MIGRATED_FILE}")" || return $FAIL
    echo "$1" > "${MIGRATED_FILE}" || return $FAIL
    return $SUCCESS
}

# PrintChangesBetween <fromVersion> <toVersion>
# Prints the changelog sections after <fromVersion> up to <toVersion>, as the
# changelog in the v<toVersion> tag has them, indented
# Can Return [SUCCESS]
PrintChangesBetween() {
    local fromVersion="$1"
    local toVersion="$2"

    local line
    local inside=0
    while IFS= read -r line; do
        if [[ "${line}" =~ ${SECTION_REGEX} ]]; then
            inside=0
            IsNewRelease "${BASH_REMATCH[1]}" "${fromVersion}" "${toVersion}" && inside=1
        elif [[ "${line}" == "## "* ]]; then
            inside=0
        fi
        [ "${inside}" -eq 1 ] && printf '%s\n' "${line:+    ${line}}"
    done < <(git show "v${toVersion}:${CHANGELOG_FILE}" 2>/dev/null)
    return $SUCCESS
}

# VerifyReleaseTag <version>
# Checks the signature on v<version>, unless SIGNED_TAGS is no
# Can Return [SUCCESS, BAD_SIGNATURE]
VerifyReleaseTag() {
    local version="$1"
    [ "${SIGNED_TAGS}" = "no" ] && return $SUCCESS

    local output
    if ! output="$(git verify-tag "v${version}" 2>&1)"; then
        printError "the tag v${version} has no signature this machine trusts, so it was not installed. Nothing was changed."
        printf '%s\n' "${output}" | sed 's/^./    &/' >&2  # sed: indent every non-empty line
        printHint "SSH-signed tags: add the release key to the file named by:   git config gpg.ssh.allowedSignersFile"
        printHint "GPG-signed tags: import the release key:   gpg --import <key-file>"
        printHint "Upgrade without checking signatures:   make upgrade SIGNED_TAGS=no"
        return $BAD_SIGNATURE
    fi
    return $SUCCESS
}

# CheckUpgradeCheckout
# Refuses when the checkout has uncommitted changes, or when the upgrade
# branch has commits of its own that resetting it would lose
# Can Return [SUCCESS, FAIL, DIRTY_TREE]
CheckUpgradeCheckout() {
    if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
        printError "upgrade needs a git checkout of the project. Nothing was changed."
        return $FAIL
    fi

    if ! git diff --quiet HEAD; then
        printError "this install has changes that are not committed, and the upgrade would overwrite them. Nothing was changed."
        printHint "See them:   git status"
        printHint "Put them aside:   git stash"
        return $DIRTY_TREE
    fi

    local branch
    branch="$(git symbolic-ref --short -q HEAD)"
    if [ "${branch}" = "${UPGRADE_BRANCH}" ] && [ -z "$(git tag --points-at HEAD --list 'v*')" ]; then
        printError "the ${UPGRADE_BRANCH} branch has commits that are not a release, and the upgrade would lose them. Nothing was changed."
        printHint "See them:   git log --oneline -5"
        printHint "Keep them on another branch first:   git branch <name>"
        return $DIRTY_TREE
    fi
    return $SUCCESS
}

# ParseUpgradeArgs [<version>] [dry-run]
# Sets TARGET_VERSION and UPGRADE_DRY_RUN from the words after `make upgrade`
# Can Return [SUCCESS, INVALID_ARGS]
ParseUpgradeArgs() {
    TARGET_VERSION=""
    UPGRADE_DRY_RUN=0

    local word
    for word in "$@"; do
        if [ "${word}" = "dry-run" ]; then
            UPGRADE_DRY_RUN=1
        elif [[ "${word}" =~ ${VERSION_REGEX} ]] && [ -z "${TARGET_VERSION}" ]; then
            TARGET_VERSION="${word}"
        else
            printError "make upgrade takes a version such as 1.5.0 and dry-run, not '${word}'. Nothing was changed."
            return $INVALID_ARGS
        fi
    done
    return $SUCCESS
}

# UpgradeInstall <versionFile> [<version>] [dry-run]
# Moves this install to v<version>, or to the newest release: checks the
# tag's signature, shows what changed, stops the app, resets UPGRADE_BRANCH
# to the tag, installs, runs the migrations, and starts the app again if it
# was running. With dry-run, stops after showing what changed
# Can Return [SUCCESS, FAIL, INVALID_ARGS, INVALID_FILE, NO_VERSION, DIRTY_TREE,
#             BAD_SIGNATURE, NO_RELEASE, MIGRATION_FAILED]
UpgradeInstall() {
    local versionFile="$1"
    shift
    ParseUpgradeArgs "$@" || return $?
    CheckUpgradeCheckout || return $?

    if ! git fetch --quiet --tags "${RELEASE_REMOTE}"; then
        printError "could not fetch the releases from ${RELEASE_REMOTE}. Nothing was changed."
        printHint "Check the remote:   git remote -v"
        return $FAIL
    fi

    local target="${TARGET_VERSION}"
    if [ -z "${target}" ]; then
        if ! target="$(GetNewestRelease)"; then
            printError "${RELEASE_REMOTE} has no release tags yet. Nothing was changed."
            return $NO_RELEASE
        fi
    elif ! git rev-parse --quiet --verify "refs/tags/v${target}" >/dev/null; then
        printError "there is no release v${target}. Nothing was changed."
        printHint "See the releases:   git tag --list 'v*' --sort=-v:refname"
        return $NO_RELEASE
    fi

    local current
    current="$(ReadVersion "${versionFile}")" || return $?
    local from
    from="$(GetMigratedVersion "${current}")"

    if VersionIsOlder "${target}" "${from}"; then
        printError "this install is at ${from}, and migrations only run forwards, so it cannot go back to ${target}. Nothing was changed."
        return $INVALID_ARGS
    fi
    # a fresh clone may be at the tag's commit, but on main: it still moves
    if [ "${target}" = "${from}" ] && [ "$(git symbolic-ref --short -q HEAD)" = "${UPGRADE_BRANCH}" ] \
        && [ "$(git rev-parse HEAD)" = "$(git rev-parse "v${target}^{commit}")" ]; then
        printSuccess "already on v${target}, the release asked for. Nothing to do."
        return $SUCCESS
    fi

    VerifyReleaseTag "${target}" || return $?

    local changes=""
    if [ "${target}" = "${from}" ]; then
        echo "Move this install onto the ${UPGRADE_BRANCH} branch, at v${target}."
    else
        echo "Upgrade from ${from} to v${target}. What changed:"
        changes="$(PrintChangesBetween "${from}" "${target}")"
        printf '%s\n' "${changes:-    (the changelog says nothing about it)}"
    fi
    if [ "${UPGRADE_DRY_RUN}" -eq 1 ]; then
        printSuccess "dry run only; nothing was changed."
        return $SUCCESS
    fi

    # recorded before anything moves, so an upgrade that stops halfway
    # runs the same migrations again next time
    SetMigratedVersion "${from}" || return $FAIL

    local wasRunning=0
    if "${SCRIPT_DIR}/service" running; then
        wasRunning=1
        make --no-print-directory stop || return $FAIL
    fi

    git checkout --quiet -B "${UPGRADE_BRANCH}" "v${target}" || return $FAIL
    if ! make --no-print-directory install; then
        printError "the code is at v${target}, but its install failed. The app is stopped."
        printHint "Fix what failed, then finish the upgrade:   make upgrade ${target}"
        return $FAIL
    fi

    # the script on disk is now the release's, so its migration code runs
    "${SCRIPT_DIR}/version" migrate "${from}" "${target}" || return $?
    SetMigratedVersion "${target}" || return $FAIL

    if [ "${wasRunning}" -eq 1 ]; then
        make --no-print-directory run prod || return $FAIL
    fi

    printSuccess "upgraded to v${target}."
    if [[ "${changes}" == *"### Upgrade steps"* ]]; then
        printWarn "these releases have Upgrade steps (above). Do any the migrations did not."
    fi
    return $SUCCESS
}

# RunMigrations <fromVersion> <toVersion>
# Runs each migration for a release after <fromVersion> up to <toVersion>,
# oldest first, and stops at the first that fails. A failed upgrade runs
# them all again, which is why each must be safe to run twice
# Can Return [SUCCESS, MIGRATION_FAILED]
RunMigrations() {
    local fromVersion="$1"
    local toVersion="$2"
    [ -d "${MIGRATIONS_DIR}" ] || return $SUCCESS

    local file
    local name
    # sort -V: version order, so to-v0.10.0 runs after to-v0.9.0
    while IFS= read -r file; do
        name="$(basename -- "${file}")"
        [[ "${name}" =~ ${MIGRATION_REGEX} ]] || continue
        IsNewRelease "${BASH_REMATCH[1]}" "${fromVersion}" "${toVersion}" || continue

        echo "Running migration ${name}"
        if ! "${file}" < /dev/null; then
            printError "the migration ${name} failed. The code is at v${toVersion} and the app is stopped."
            printHint "Fix what failed, then finish the upgrade:   make upgrade ${toVersion}"
            return $MIGRATION_FAILED
        fi
    done < <(find "${MIGRATIONS_DIR}" -maxdepth 1 -type f -name 'to-v*' | sort -V)
    return $SUCCESS
}
