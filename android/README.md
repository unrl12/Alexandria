# Alexandria Stream for Android

[Download the signed APK](https://github.com/unrl12/Alexandria/releases/download/stream-v1.2.0/Alexandria-Stream-1.2.0.apk) · [Release and checksum](https://github.com/unrl12/Alexandria/releases/tag/stream-v1.2.0)

Stream is an online companion to the Alexandria server. It reads chapters from your library and saves pages, bookmarks and reading activity to the selected server profile. It requires Android 8 or later and a current Android System WebView.

## Pair a phone

1. Open your server in the phone's browser. Verify that HTTPS works without a certificate warning. Use the same address in Stream, including a nonstandard port. Enter the origin only, for example `https://reader.example.org:8792`.
2. In the web dashboard, open **Settings → Reader access → Pair reader**. Give the phone a unique label and choose the same profile as the web reader (normally `owner`). A different profile has separate history and progress.
3. For reading and sync, decline download permissions. To browse native sources and manage subscriptions, approve both queue and catalog access.
4. Copy the one-time reader token into Stream. Keep the owner key on the server. Open a library chapter and change pages, then reopen it on the other device to see the saved position. If you have the same chapter open twice, the app asks before overwriting a newer position.

The pairing token is encrypted using Android Keystore and bound to the server origin. **Change server** clears the pairing locally. Revoke lost or unused reader tokens from the web dashboard. Download management operates on the server. Stream needs a connection for reading and sync.

## Reaching a standalone server

The default desktop launcher binds to localhost with a self-signed certificate. A phone needs a reachable HTTPS endpoint with a certificate Android trusts. For example, use a private HTTPS reverse proxy on the server with a trusted certificate for your own DNS name. Restrict access to your private network. For Alexandria 0.4.1 the proxy should connect to `https://127.0.0.1:8792` with TLS server name `localhost`, trust the generated `config/alexandria.crt`, and send `Host: localhost:8792`. Validate the incoming Origin against the public-facing HTTPS name before translating it to `https://localhost:8792`. Omit Forwarded and X-Forwarded-Host. An existing private Alexandria endpoint with a trusted HTTPS certificate can be used directly.

## Build

Use Python 3.11+, JDK 17, Android SDK Platform 36 and Build Tools 35.0.0. Set `JAVA_HOME` and `ANDROID_HOME` to the JDK and SDK roots. From the repository root:

```sh
python3 android/build.py
```

This produces an unsigned APK in the android directory. For an installable build, set `ALEX_SIGNING_KEY` to the absolute path of your own keystore and provide `ALEX_SIGNING_PASSWORD` through your private environment. Use the same password for the keystore and key. Keep all signing materials outside the repository. The build verifies the signed APK with apksigner.

The public package is `io.github.unrl12.alexandria.stream`. It can coexist with earlier private builds and requires fresh pairing. The official signing certificate SHA-256 fingerprint is `8fb4ea5c2197acbf1970461f90b3105fceac434780290325e67112c8c986eba4`.
