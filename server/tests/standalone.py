"""Exercise the unpacked release with an isolated, temporary library."""
import argparse
import http.client
import json
import os
from pathlib import Path
import runpy
import socket
import ssl
import subprocess
import tempfile
import time
import zipfile

base = Path(__file__).resolve().parents[2]
parser = argparse.ArgumentParser()
parser.add_argument("--java", action="store_true")
args = parser.parse_args()
busy = runpy.run_path(str(base/"start"))["busy"]
status = {"downloadStatus":{"state":"STOPPED","queue":[]},"libraryUpdateStatus":{"jobsInfo":{"isRunning":False}}}
assert not busy(status)
status["downloadStatus"]["queue"].append({"state":"DOWNLOADING"})
assert busy(status)
status["downloadStatus"]["queue"].clear()
status["libraryUpdateStatus"]["jobsInfo"]["isRunning"] = True
assert busy(status)

def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        return sock.getsockname()[1]

port = free_port()
java_port = free_port()
def request(path, body=None):
    con = http.client.HTTPSConnection("localhost",port,timeout=90,context=ssl._create_unverified_context())
    try:
        con.request("POST" if body else "GET","/api/v1/"+path,
                    json.dumps(body) if body else None,
                    {"Authorization":"Bearer "+token,"Content-Type":"application/json"})
        response = con.getresponse()
        data = response.read()
        assert response.status == 200,(path,response.status)
        return json.loads(data)
    finally:
        con.close()

def running():
    return bool(subprocess.check_output(["docker","ps","-q","--filter","name=^/"+name+"$"]).strip())

with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    name = None
    try:
        for iteration in range(2):
            command = [str(base/"start"),"--data",temp,"--port",str(port),
                       "--java-port",str(java_port),"--java-idle-seconds","4"]
            if not args.java:
                command.append("--native-only")
            server = subprocess.Popen(command)
            try:
                token = ""
                for _ in range(100):
                    assert server.poll() is None
                    try:
                        owner = (root/"config/owner").read_text().strip()
                        token = request("session",{"key":owner})["token"]
                        break
                    except OSError:
                        time.sleep(.1)
                assert token
                if not iteration:
                    shelf = root/"Shelf"/"Example"
                    shelf.mkdir(parents=True)
                    with zipfile.ZipFile(shelf/"1.cbz","w") as archive:
                        archive.write(base/"server/web/icon.png","1.png")
                    subprocess.run([str(base/"server/deploy/import-cbz"),str(shelf),"--apply"],
                                   env=dict(os.environ,ALEX_HOME=temp),check=True)
                assert request("library")["items"][0]["title"] == "Example"
                assert request("sources?native=1")["sources"]["nodes"]
                request("summary")
                if args.java:
                    name = "alexandria-"+(root/"config/instance").read_text()[:12]
                    assert not running()
                    assert "extensionStores" in request("extensions")
                    assert running()
                    assert "fetchSourceManga" in request("search?source=0&page=1")
                    for _ in range(40):
                        if not running():
                            break
                        time.sleep(1)
                    assert not running()
                    request("summary")
                    assert not running()
                    if not iteration:
                        assert "extensionStores" in request("extensions")
                        assert running()
            finally:
                server.terminate()
                server.wait(timeout=55)
    finally:
        if name:
            subprocess.run(["docker","volume","rm",name+"-library"],check=True)
print("Standalone smoke test passed")
