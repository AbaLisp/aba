# Opt in to saving a script lockfile

Cargo generates the lockfile for an Aba script's Rust dependencies in the build cache by default. A script opts into saving a copy beside its source by calling `(gen-lock? true)`. Calling `(gen-lock? false)` selects the default cache-only behavior. This keeps single-file scripts simple and gives authors a way to share the exact dependency resolution when they need it.

When a saved lockfile exists beside the script, Aba automatically uses it to resolve Rust dependencies before building and running the script.

If the saved lockfile cannot satisfy the script's dependency requirements, Aba stops and reports that the lockfile needs an explicit refresh. A normal run leaves the saved lockfile intact.

A separate command refreshes the saved lockfile without running the script.
