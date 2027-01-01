# Contributing to Alexandria

Start from a clean checkout and run `./build`. Use a temporary data directory for experiments. Describe the affected reader flow, expected result and reproduction steps in a pull request. Include a small regression test when changing data formats or engine behavior.

## Check a change

Run from the root with a current Rust toolchain, Python 3.11+, Node.js and OpenSSL:

```sh
node --check server/web/app.js
cd server
cargo test --locked
python3 tests/check.py
python3 tests/standalone.py
```

With Docker and the Suwayomi image available, also run `python3 tests/standalone.py --java`. It uses a fresh temporary library, generates a one-page CBZ, checks cold starts, tests automatic shutdown with a four-second timeout, reopens the library and removes its test volume. The fixture suite uses localhost port 18792.

Keep credentials, database snapshots, real comics and private hostnames out of commits, screenshots and logs. Use generated fixtures for reader tests. Preserve upstream notices when adapting existing code.
