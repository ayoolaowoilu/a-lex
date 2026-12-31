# Contributing to A-LEX

Thanks for your interest in improving A-LEX. Bug reports, documentation
updates, and focused pull requests are welcome.

## Before you start

- Search existing issues and pull requests before opening a new one.
- For a large change, open an issue first to discuss the approach.
- Keep pull requests focused and explain what changed and why.
- Do not commit passwords, API keys, signing keys, or other private data.

## Frontend development (MSW mocking)

The web dashboard lives in `site/` (plain HTML/CSS/JS embedded into the `alex`
CLI via `rust-embed`). To work on the frontend locally without a running
backend, MSW intercepts `/api/*` requests using the handlers in
`site/static/js/mocks/handlers.js`:

- Serve `site/` locally on port `4173` (MSW auto-enables on `localhost:4173` /
  `127.0.0.1:4173`, or on any local host with `?mock=1`; disable with `?mock=0`).
- After editing files under `site/static/js/mocks/`, rebuild the browser bundle:
  ```sh
  npm install
  npm run build:mocks
  ```
- Production `alex --web` builds automatically exclude `mockServiceWorker.js`
  and `static/js/mocks*` (see `src/local_web.rs`) and talk directly to the API
  origin configured in `server.txt`.

## Development checks

Run the checks relevant to your changes before submitting:

```sh
cargo fmt --all -- --check
cargo test --locked
cargo test --manifest-path a-lex-server/Cargo.toml --locked
node --check site/static/js/app.js
git diff --check
```

If you add or change behavior, include a focused test when practical. Update
the README or other user documentation when a command or user-visible feature
changes.

## Pull requests

1. Create a branch for your change.
2. Make the change and run the relevant checks above.
3. Open a pull request against `main`.
4. Describe the user-visible behavior, link related issues, and report which
   checks passed or could not be run.

By submitting a contribution, you agree that it is provided under the
project's Apache License 2.0, unless you and the project maintainers agree
otherwise in writing.
