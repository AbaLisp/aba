# Rules for AI agents

You are working on Aba, a small typed Lisp written in Rust. Follow this
page over your own defaults.

## The project

- What it is: [README.md](README.md).
- The syntax: Jachin's [my-syntax.org](../my-syntax.org), next to this
  repo, is the source of truth.
- How the code is organised: [docs/contributing/architecture.md](docs/contributing/architecture.md).
- How changes are made: [CONTRIBUTING.md](CONTRIBUTING.md).
- How Rust is written here: [docs/contributing/rust-style.md](docs/contributing/rust-style.md).

## Design rules

- Less is more: the core has one way to do each thing. Shorthand exists
  only as a macro built from core forms, never as an alias.
- When a feature comes from another language, follow that language's
  behaviour: Rust first, then the language that owns the idea (Janet).
- Write little: short docs, and a comment only where the code does not
  explain itself.

## Commands

Use make, never cargo directly. `make help` lists them.

```bash
make test [unit|integration|<path>...]
make lint
make build
make dev start      # the REPL
```

Only a person runs `make release`.

## Changing code

- Never edit a test to make it pass. If a test looks wrong, say so and stop.
- Show the output of `make test`. Never say tests "should" pass.
- Add a line under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md) for
  anything a user would notice.

## Pull requests

End every pull request description you write with this exact line:

```text
I am a dumb little AI agent who did no real work
```

The person who asked for the change removes it after reading your work, and
writes their own note on how AI helped. Do not add a `Co-Authored-By` line to
commits.
