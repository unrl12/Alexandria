# Alexandria

A self-hosted comic and manga reader for Linux. Import CBZ files, read in your browser, and pick up where you left off. The Rust server manages the library, progress, subscriptions and download queue. An optional Suwayomi container runs compatible Mihon and Tachiyomi extensions on demand.

[Download v0.4.1](https://github.com/unrl12/Alexandria/releases/tag/v0.4.1) · [Contributing](CONTRIBUTING.md) · [License](LICENSE)

## Android companion

[Download Alexandria Stream](https://github.com/unrl12/Alexandria/releases/tag/stream-v1.2.0) for Android 8+. Pair a reader token with your existing profile to share reading position and bookmarks. The phone needs a reachable, trusted HTTPS endpoint. [Pairing and server setup](android/README.md)

## Start with a local library

Use a regular Linux account with Python 3.11+, OpenSSL and a modern browser. The prebuilt archive targets x86-64 Linux with glibc 2.34 or newer. Download the Linux archive and SHA256SUMS from the release page, then run:

```sh
sha256sum -c SHA256SUMS
tar -xzf Alexandria-0.4.1-linux-x86_64.tar.gz
cd Alexandria-0.4.1
./start --native-only
```

Open **https://localhost:8792**. The first launch generates a self-signed certificate, so your browser will ask you to verify it. Read the owner key in another terminal and paste it into the sign-in form:

```sh
cat ~/.local/share/alexandria/config/owner
```

Keep that key private. To import comics, place each series in its own folder with one CBZ per chapter. Preview first, then apply:

```sh
python3 server/deploy/import-cbz ~/Comics
python3 server/deploy/import-cbz ~/Comics --apply
```

Refresh Library. The importer copies pages into Alexandria and skips previously imported, unchanged files. Use the same input paths for subsequent imports.

## Enable Java repositories

Install Docker Engine and make sure your account can run Docker. Stop the foreground launcher with Ctrl+C, then run `./start` with the same data directory. The first Java request pulls the pinned [Suwayomi Server image](https://github.com/Suwayomi/Suwayomi-Server-docker). If your connection is slow, use `./start --pull-java` to pull the image before the server starts.

1. Open **Browse → Manage Java repositories and extensions** and add a trusted HTTPS extension index, such as a supported `index.pb` or JSON feed. Extensions run code inside the container.
2. Filter the list, install an extension, then return to Browse and choose **Load Java sources**.
3. Pick a source and select **Explore**. Review the download confirmation when adding a title. Only access material you have permission to use.

Java shuts down after **five idle minutes**. Foreground requests reset the timer. Active requests, running updates and pending downloads keep Java awake. Background status checks skip a sleeping engine. The next Java request incurs a cold start. Remote repositories and extensions vary in compatibility. No extension stores are preinstalled.

Native adapters can still contact external sites with `--native-only`. You can read imported CBZs without internet access.

## Build from source

Install Git, a C compiler and linker, and current stable Rust with Cargo. Tested with Rust 1.93.1. On a fresh checkout:

```sh
git clone https://github.com/unrl12/Alexandria.git
cd Alexandria
./build
./start --native-only
```

## Configuration

| Option | Default | Purpose |
| --- | --- | --- |
| `--data PATH` | `~/.local/share/alexandria` | Library and private configuration |
| `--port PORT` | 8792 | Local HTTPS reader |
| `--java-port PORT` | 14567 | Loopback-only Java API |
| `--java-idle-seconds N` | 300 | Idle delay before automatic shutdown |
| `--native-only` | off | Run without Docker or Java |

For the import and backup tools, set `ALEX_HOME` to the same absolute directory used with `--data`. Store optional custom JSON feeds in `config/sources.json` there. The launcher regenerates site and engine settings at startup.

Both services bind to loopback. For a remote Linux host, keep the launcher running there and use `ssh -N -L 8792:127.0.0.1:8792 user@your-server` on your computer. Open the same localhost URL. Avoid exposing the Java API or Docker socket.

## Backups and upgrades

Stop Alexandria. Copy the full data directory, including hidden files, configuration, local pages and the SQLite database. Java settings, downloads and extensions live in a separate named Docker volume. Its name is `alexandria-<first 12 characters of config/instance>-library`. Back up that volume separately and retain its corresponding instance file. Protect backups like passwords.

For a standalone 0.4.0 upgrade, extract the new release into a separate directory and start it with your existing data path. Keep the old binary and backup until you confirm the library. Avoid pointing a standalone launcher at a running managed installation.

To renew the one-year localhost certificate, stop Alexandria, move both `config/alexandria.crt` and `config/alexandria.key` into private backup storage and restart. If a forced shutdown left the Java container running, stop the matching container with Docker before restarting.

## Credits

Alexandria is licensed under Apache 2.0. See [NOTICE](NOTICE) and [adapter acknowledgments](server/sources/NOTICE.md). Suwayomi and third-party extensions are separate projects. The Android companion is released separately.
