"""Build the bundled web reader and optionally sign with a private PKCS12 key."""
from pathlib import Path
import os
import subprocess
import tempfile
import zipfile

root = Path(__file__).resolve().parent
os.chdir(root)
sdk = Path(os.environ["ANDROID_HOME"]).resolve()
tools = sdk / "build-tools/35.0.0"
platform = sdk / "platforms/android-36/android.jar"
java = Path(os.environ["JAVA_HOME"]) / "bin"
suffix = ".exe" if os.name == "nt" else ""


def run(program, *args):
    subprocess.run([str(program) + suffix, *args], check=True)


def signer(*args):
    run(java / "java", "-jar", tools / "lib/apksigner.jar", *args)


with tempfile.TemporaryDirectory() as tmp:
    out = Path(tmp)
    classes = out / "classes"
    classes.mkdir()
    raw = out / "raw.apk"
    run(tools / "aapt2", "compile", "--dir", "res", "-o", out / "resources.zip")
    run(tools / "aapt2", "link", "-I", platform, "--manifest", "AndroidManifest.xml",
        "-A", "assets", "-o", raw, out / "resources.zip")
    run(java / "javac", "-encoding", "UTF-8", "-source", "11", "-target", "11",
        "-classpath", platform, "-d", classes, "Reader.java")
    run(java / "java", "-cp", tools / "lib/d8.jar", "com.android.tools.r8.D8",
        "--min-api", "26", "--lib", platform, "--output", out, *sorted(classes.rglob("*.class")))
    with zipfile.ZipFile(raw, "a") as apk:
        apk.write(out / "classes.dex", "classes.dex")
    aligned = out / "aligned.apk"
    run(tools / "zipalign", "-f", "4", raw, aligned)
    if os.environ.get("ALEX_SIGNING_KEY"):
        if not os.environ.get("ALEX_SIGNING_PASSWORD"):
            raise SystemExit("Set ALEX_SIGNING_PASSWORD for the keystore and key.")
        result = out / "signed.apk"
        signer("sign", "--ks", os.environ["ALEX_SIGNING_KEY"], "--ks-pass",
               "env:ALEX_SIGNING_PASSWORD", "--out", result, aligned)
        signer("verify", "--verbose", "--print-certs", result)
        name = "Alexandria-Stream-1.2.0.apk"
    else:
        result = aligned
        name = "Alexandria-Stream-unsigned.apk"
    Path(name).write_bytes(result.read_bytes())
    print(name)
