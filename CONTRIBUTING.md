# Contributing to Aba

Check that everything passes before you change anything:

```bash
make test
make lint
```

`make help` lists every command.

## Making a change

1. Write the signature and doc comment, with a body that calls `todo!()`.
   Someone other than the author reads it.
2. Write the tests and watch them fail: `make test <path>`.
3. Write the body. Never change a test to make it pass.

Where code goes is in
[architecture.md](docs/contributing/architecture.md). How Rust is written
is in [rust-style.md](docs/contributing/rust-style.md).

## Commits and pull requests

- One change per commit, with its tests.
- `make lint` and `make test` pass before you open a pull request.
- Say in the pull request whether an AI helped, and with what.
- Add a line under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md) for
  anything a user would notice.

## License

This project has no license yet, so all rights are reserved. By
contributing, you agree that your contribution may be released under the
license that is picked.
