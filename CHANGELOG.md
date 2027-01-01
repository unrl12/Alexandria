# Android Stream 1.2.0

* Choose a private HTTPS server during setup or switch servers in Settings.
* Sync pages and bookmarks with a reader token, including read-only library access.
* Bind encrypted pairing data to the chosen server.

# 0.4.1

* Start Suwayomi when a Java feature is used. Stop after five idle minutes by default.
* Keep the Rust library, local reader and native feeds available while Java sleeps.
* Load Java sources explicitly in Browse. Protect downloads and library updates from idle shutdown.
* Add a standalone build script, fresh-install checks and configurable storage.
* Start with an empty remote catalog and fetch metadata on demand.
