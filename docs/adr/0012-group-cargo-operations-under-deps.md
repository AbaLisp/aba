# Group Cargo operations under deps

Aba provides a `deps` command that reads Rust dependency declarations from Aba source and delegates dependency resolution to Cargo. Its first action is `aba deps update SCRIPT`, which refreshes the saved lockfile without running the script. The command gives related dependency operations a common entry point.
