# Repository instructions

## GitHub

1. Use the GitHub CLI (`gh`) first for GitHub operations. To push local commits, run `git -c credential.helper= -c 'credential.helper=!gh auth git-credential' push` with the requested remote and ref.
2. If `gh` is missing or the operation fails because its login is unusable, ask the user to install it or sign in.
3. If the user declines setup, retry Git operations with Git's default credentials.
