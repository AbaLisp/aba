# Release commands for `version`. Sourced only.
#
# `make release` runs CheckRelease, then the project's checks, then
# CutRelease. Nothing leaves this machine: the push is printed, not run.
# Sources: https://semver.org/spec/v2.0.0.html ; man git-tag (annotated and
# signed tags)

RELEASE_BRANCH="main"
RELEASE_REMOTE="origin"
# a release goes out without these, but should not
LICENSE_FILES=(LICENSE LICENSE.md LICENSE.txt COPYING)
CONTRIBUTING_FILE="CONTRIBUTING.md"

# CheckRelease <versionFile> [<lockFile>...]
# Fails fast, before any test runs: on the release branch, no changes except
# the bumped version files, no tag for this version yet, and notes waiting in
# the changelog, and a key to sign the tag with. Prints what the release will be
# Can Return [SUCCESS, FAIL, INVALID_FILE, NO_VERSION, DIRTY_TREE, TAG_EXISTS, NO_NOTES,
#             NO_SIGNING_KEY]
CheckRelease() {
    local versionFile="$1"

    if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
        printError "release needs a git repository. Nothing was changed."
        return $FAIL
    fi

    local branch
    branch="$(git symbolic-ref --short -q HEAD)"
    if [ "${branch}" != "${RELEASE_BRANCH}" ]; then
        printError "releases are cut from ${RELEASE_BRANCH}, and this checkout is on '${branch:-no branch}'. Nothing was changed."
        printHint "Switch and update:   git switch ${RELEASE_BRANCH} && git pull"
        return $FAIL
    fi

    # every tracked change except the release files themselves
    local excludes=()
    local file
    for file in "$@" "${CHANGELOG_FILE}"; do
        excludes+=(":(exclude)${file}")
    done
    local otherChanges
    otherChanges="$(git diff --name-only HEAD -- . "${excludes[@]}")"
    if [ -n "${otherChanges}" ]; then
        printError "these changes are not committed, and would not be in the release. Nothing was changed."
        printf '%s\n' "${otherChanges}" | sed 's/^./    &/' >&2  # sed: indent every non-empty line
        printHint "Commit them, or put them aside:   git stash"
        return $DIRTY_TREE
    fi

    local version
    version="$(ReadVersion "${versionFile}")" || return $?
    if git rev-parse --quiet --verify "refs/tags/v${version}" >/dev/null; then
        printError "the tag v${version} already exists. Nothing was changed."
        printHint "Raise the version first:   make bump patch|minor|major"
        return $TAG_EXISTS
    fi

    local notes
    notes="$(GetUnreleasedNotes)"
    if [ -z "${notes}" ]; then
        printError "${CHANGELOG_FILE} has nothing under '${UNRELEASED_HEADING}', so the release would have no notes. Nothing was changed."
        printHint "Write what changed there (Added / Changed / Fixed), then release again."
        return $NO_NOTES
    fi

    if [ "${SIGNED_TAGS}" != "no" ] && [ -z "$(git config user.signingkey)" ]; then
        printError "release tags are signed, and git has no signing key set. Nothing was changed."
        printHint "Sign with an SSH key:   git config --global gpg.format ssh"
        printHint "                        git config --global user.signingkey ~/.ssh/id_ed25519.pub"
        printHint "Or release unsigned:    make release SIGNED_TAGS=no"
        return $NO_SIGNING_KEY
    fi

    WarnMissingProjectFiles

    local signed="a signed tag"
    [ "${SIGNED_TAGS}" = "no" ] && signed="an unsigned tag"
    echo "Release v${version} from ${RELEASE_BRANCH}, as ${signed}, with these notes:"
    printf '%s\n' "${notes}" | sed 's/^./    &/'  # sed: indent every non-empty line
    return $SUCCESS
}

# WarnMissingProjectFiles
# Warns, without stopping the release, when the project has no license or no
# contributing guide. With no license, nobody may reuse what is released
# Can Return [SUCCESS]
WarnMissingProjectFiles() {
    local file
    local hasLicense=0
    for file in "${LICENSE_FILES[@]}"; do
        [ -f "${file}" ] && hasLicense=1
    done

    if [ "${hasLicense}" -eq 0 ]; then
        printWarn "there is no LICENSE file, so this release is all rights reserved: nobody may reuse it."
        printHint "Pick one when ready: https://choosealicense.com"
    fi
    if [ ! -f "${CONTRIBUTING_FILE}" ]; then
        printWarn "there is no ${CONTRIBUTING_FILE}, so contributors and their AI agents have no rules to follow."
        printHint "Start from the template in jachins-pillars-of-project-layout."
    fi
    return $SUCCESS
}

# CutRelease <versionFile> [<lockFile>...]
# Dates the changelog, commits the release files as "Release v<version>",
# tags that commit with the notes, and prints the one push command
# Can Return [SUCCESS, FAIL, INVALID_FILE, NO_VERSION, DIRTY_TREE, TAG_EXISTS, NO_NOTES,
#             NO_SIGNING_KEY]
CutRelease() {
    local versionFile="$1"

    # checks again, since the tests ran in between and may have changed files
    CheckRelease "$@" >/dev/null || return $?

    local version
    version="$(ReadVersion "${versionFile}")" || return $?
    local notes
    notes="$(GetUnreleasedNotes)"

    if ! DateChangelog "${version}" "$(date +%Y-%m-%d)"; then
        printError "could not date ${CHANGELOG_FILE}. Nothing was committed."
        printHint "Put it back:   git checkout -- ${CHANGELOG_FILE}"
        return $FAIL
    fi

    local releaseFiles=()
    local file
    for file in "$@" "${CHANGELOG_FILE}"; do
        [ -f "${file}" ] && releaseFiles+=("${file}")
    done

    git add -- "${releaseFiles[@]}" || return $FAIL
    git commit --quiet -m "Release v${version}" || return $FAIL
    local tagMode="--sign"
    [ "${SIGNED_TAGS}" = "no" ] && tagMode="--annotate"
    git tag "${tagMode}" "v${version}" -m "Release v${version}" -m "${notes}" || return $FAIL

    printSuccess "v${version} is committed and tagged on this machine. Publish both at once:"
    printHint "git push --atomic ${RELEASE_REMOTE} ${RELEASE_BRANCH} v${version}"
    return $SUCCESS
}
