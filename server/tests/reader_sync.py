"""Confirm that a least-privilege Android reader and the web owner share a profile."""
import os
from pathlib import Path
import subprocess
import zipfile

# Reuse the release's isolated localhost server and temporary credentials.
exec(Path("tests/check.py").read_text().split("\ntry:\n    start()")[0])
(root / "engines.json").write_text('{"native_only":true}')
start()
try:
    token = call("session", dict(key=owner))["token"]
    shelf = root / "Shelf" / "Example"
    shelf.mkdir(parents=True)
    with zipfile.ZipFile(shelf / "1.cbz", "w") as archive:
        for i in range(1, 4):
            archive.writestr(f"{i}.png", icon)
    subprocess.run(["deploy/import-cbz", str(shelf), "--apply"],
                   env=dict(os.environ, ALEX_HOME=str(root)), check=True)
    sid = call("library")["items"][0]["id"]
    cid = call("series?id=" + sid)["chapters"][0]["id"]
    reader = call("action", dict(op="device", id="Stream", profile="owner"))["token"]
    state = call("status", auth=reader)
    assert not state["admin"] and not state["queue_control"] and not state["catalog_control"]
    path = "read?id=" + cid
    progress = call(path, auth=reader)["progress"]
    update = dict(op="progress", id=cid, page=2, rev=progress["rev"], mark=True)
    assert call("action", update, auth=reader)["ok"]
    shared = call(path)["progress"]
    assert shared["page"] == 2 and shared["mark"] == 1
    assert call("action", dict(update, page=3, rev=shared["rev"], mark=False))["ok"]
    assert call(path, auth=reader)["progress"]["page"] == 3
    assert call("action", update, auth=reader)["conflict"]["page"] == 3
    device = next(x for x in call("status")["devices"] if x["label"] == "Stream")
    call("action", dict(op="revoke", id=device["id"]))
    call(path, auth=reader, code=401)
    print("Shared progress, bookmarks, conflict detection and revocation passed.")
finally:
    stop()
